use cbvault_fixtures::{classic,twocbh,TempDb};
use gigachess::Board;
use std::{fs,path::Path};
fn copy(t:&TempDb,out:&Path){
    fs::create_dir_all(out).unwrap();
    for e in fs::read_dir(t.dir()).unwrap(){let e=e.unwrap();fs::copy(e.path(),out.join(e.file_name())).unwrap();}
}
fn main(){
    let root=std::env::args_os().nth(1).expect("output directory");let root=Path::new(&root);
    let mut classic=classic::Builder::new();
    let stream=classic::encode(&Board::startpos(),&[classic::Tok::Mv("e2e4"),classic::Tok::Mv("e7e5"),classic::Tok::End],0,false);
    let record=classic::move_record(0,None,None,&stream);
    classic.game(&record);
    classic.text(&[(0,b"test guide")]);
    copy(&classic.write("synthetic-classic"),&root.join("classic"));
    let t=TempDb::create("synthetic-modern");
    let mut modern=twocbh::Builder::new();
    let offset=modern.moves(1,&twocbh::words(&mut Board::startpos(),"d2d4 d7d5"));
    modern.game(offset);
    modern.write_to(&t);
    copy(&t,&root.join("modern"));
}
