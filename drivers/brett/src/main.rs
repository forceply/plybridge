use anyhow::{Context, Result, bail};
use brett_format_driver::{
    cbh,
    library::{GameLibrary, PgnLibrary},
    pgn, scid, twocbh,
};
use std::{
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::Path,
};

fn source(path: &Path) -> Result<Box<dyn GameLibrary>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    Ok(match ext.as_str() {
        "cbh" => Box::new(cbh::CbhLibrary::open(path)?),
        "2cbh" => Box::new(twocbh::TwoCbhLibrary::open(path)?),
        "si3" | "si4" => Box::new(scid::ScidLibrary::open(path)?),
        "pgn" => Box::new(PgnLibrary::build(path)?),
        _ => bail!("Brett isolated format not admitted: {ext}"),
    })
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("Brett isolated format driver 0.3.5 (bc6a4104f502c12a2df49feed5965fdc26e35bb1)");
        return Ok(());
    }
    if args.len() != 3 {
        bail!(
            "usage: brett-format-driver export-pgn SOURCE NEW.pgn | write SOURCE.pgn NEW.cbh|2cbh|si4"
        );
    }
    let src = Path::new(&args[1]);
    let dst = Path::new(&args[2]);
    if dst.symlink_metadata().is_ok() {
        bail!("Destination already exists");
    }
    let library = source(src)?;
    match args[0].to_str().unwrap_or_default() {
        "export-pgn" => {
            let out = OpenOptions::new().write(true).create_new(true).open(dst)?;
            let mut writer = BufWriter::new(out);
            let mut games = 0usize;
            for i in 0..library.len() {
                if library.game_record_meta(i).deleted {
                    continue;
                }
                let game = library
                    .load(i)
                    .with_context(|| format!("Brett record {i}"))?;
                pgn::write_game(&mut writer, &game)?;
                games += 1;
            }
            writer.flush()?;
            writer.get_ref().sync_all()?;
            eprintln!("{games} records");
        }
        "write" => {
            if src.extension().and_then(|s| s.to_str()) != Some("pgn") {
                bail!("Only PGN input is admitted to the reference writer");
            }
            // The app supplies a fresh disposable family directory. Refuse
            // existing same-stem companions even if called directly; actual
            // verification/publication remain the caller's responsibility.
            let parent = dst
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let stem = dst
                .file_stem()
                .and_then(|n| n.to_str())
                .context("UTF-8 destination family name required")?;
            for entry in std::fs::read_dir(parent)? {
                let candidate = entry?.path();
                if candidate
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(stem))
                {
                    bail!("Destination family already has a member");
                }
            }
            let games = (0..library.len()).map(|i| library.load(i));
            match dst.extension().and_then(|s| s.to_str()).unwrap_or_default() {
                "cbh" => eprintln!("{:?}", cbh::write_database(dst, games)?),
                "2cbh" => eprintln!("{:?}", twocbh::write_database(dst, games)?),
                "si4" => eprintln!(
                    "{:?}",
                    scid::write_database(dst, "PlyBridge independent fixture", games)?
                ),
                _ => bail!("Unsupported writer format"),
            }
        }
        _ => bail!("Unsupported command"),
    }
    Ok(())
}
