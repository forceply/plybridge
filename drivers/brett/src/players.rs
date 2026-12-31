//! Verbatim MIT Brett excerpts; see full LICENSE and extraction manifest.
const HONORIFICS: &[&str] = &["dr", "prof", "ing", "mag", "dipl", "jr", "sr"];
const PLACEHOLDERS: &[&str] = &[
    "bye",
    "forfeit",
    "unpaired",
    "vacant",
    "unknown",
    "none",
    "n/a",
    "na",
    "nn",
    "n n",
    "n.n.",
    "n.n",
    "tbd",
    "anonymous",
    "?",
];

/// Canonical player identity. Word order and punctuation are ignored so
/// `Carlsen, Magnus` and `Magnus Carlsen` resolve to the same person.
pub fn player_key(name: &str) -> Option<String> {
    let trimmed = name.trim().to_ascii_lowercase();
    if PLACEHOLDERS.contains(&trimmed.as_str()) {
        return None;
    }
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
        .collect();
    if words.is_empty() {
        return None;
    }
    if words.len() == 1 && PLACEHOLDERS.contains(&words[0].as_str()) {
        return None;
    }
    // Strip common academic/generational honorific tokens when at least one
    // non-honorific token remains. Generational suffixes ("jr", "sr") are
    // stripped when appended after punctuation (e.g. "Mustermann, Max, Jr."),
    // preserving distinct generational names like "Magnus Carlsen Jr".
    let non_honorifics: Vec<String> = words
        .iter()
        .filter(|word| {
            if !HONORIFICS.contains(&word.as_str()) {
                return true;
            }
            if *word == "jr" || *word == "sr" {
                let lower = name.to_ascii_lowercase();
                let is_suffixed = lower.match_indices(word.as_str()).any(|(idx, _)| {
                    let prefix = name[..idx].trim_end();
                    prefix.ends_with(',') || prefix.ends_with('.')
                });
                !is_suffixed
            } else {
                false
            }
        })
        .cloned()
        .collect();
    let mut words = if !non_honorifics.is_empty() {
        non_honorifics
    } else {
        words
    };
    words.sort_unstable();
    words.dedup();
    let key = words.join(" ");
    if PLACEHOLDERS.contains(&key.as_str())
        || (words.len() == 1 && PLACEHOLDERS.contains(&words[0].as_str()))
    {
        return None;
    }
    Some(key)
}

/// Split a name into normalized alphanumeric tokens, dropping standalone
/// numbers (ChessABC enumeration suffixes such as the `1` in `M 1`).
fn name_tokens(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphabetic())
        .filter(|token| !token.is_empty())
        .map(|token| token.to_lowercase())
        .filter(|token| token.chars().any(|c| c.is_alphabetic()))
        .collect()
}

/// Surname of a normalized token list: the comma head (`Surname, Given`) or
/// the last token (`First Surname`).
fn surname_of(full: &str, tokens: &[String]) -> String {
    if let Some((head, _)) = full.split_once(',') {
        name_tokens(head).join("")
    } else {
        tokens.last().cloned().unwrap_or_default()
    }
}

/// Match a canonical full name (`Surname, First`) against a truncated or
/// enumerated ChessABC-style candidate (`Surname, F`, `Surname, F.`,
/// `Surname, F 1`, `Surname,F`, or a reordered `First Surname`).
///
/// Comparison is case- and punctuation-insensitive; the surname must match
/// exactly while the given name may match exactly or by initial. A missing
/// given part on either side still matches on the surname alone.
pub fn matches_truncated_or_enumerated_name(full: &str, cand: &str) -> bool {
    let full_tokens = name_tokens(full);
    let cand_tokens = name_tokens(cand);
    if full_tokens.is_empty() || cand_tokens.is_empty() {
        return false;
    }
    let surname = surname_of(full, &full_tokens);
    if surname.is_empty() || !cand_tokens.contains(&surname) {
        return false;
    }
    let full_given: Vec<&String> = full_tokens
        .iter()
        .filter(|token| **token != surname)
        .collect();
    let cand_given: Vec<&String> = cand_tokens
        .iter()
        .filter(|token| **token != surname)
        .collect();
    // Surname-only on either side matches on the surname alone. Repeated
    // surnames (e.g. double-barrelled names tokenized twice) are ignored.
    let Some(full_first) = full_given.first().map(|token| token.as_str()) else {
        return true;
    };
    let Some(cand_first) = cand_given.first().map(|token| token.as_str()) else {
        return true;
    };
    if full_first == cand_first {
        return true;
    }
    match (full_first.chars().next(), cand_first.chars().next()) {
        (Some(f), Some(c)) if f == c => {
            // An initial on either side matches the full token: `M` matches
            // `martin` and vice versa.
            full_first.chars().count() == 1 || cand_first.chars().count() == 1
        }
        _ => false,
    }
}

fn ascii_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            current.push(c.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn contains_token_subslice(tokens: &[String], sub: &[&str]) -> bool {
    if sub.is_empty() || tokens.len() < sub.len() {
        return false;
    }
    tokens
        .windows(sub.len())
        .any(|window| window.iter().zip(sub.iter()).all(|(w, s)| w == *s))
}

fn is_chesscom_tournament_event_name(event: &str) -> bool {
    let tokens = ascii_tokens(event);
    contains_token_subslice(&tokens, &["titled", "tuesday"])
        || contains_token_subslice(&tokens, &["arena", "kings"])
        || contains_token_subslice(&tokens, &["pro", "chess", "league"])
        || contains_token_subslice(&tokens, &["pro", "league"])
        || contains_token_subslice(&tokens, &["speed", "chess", "championship"])
        || contains_token_subslice(&tokens, &["bullet", "chess", "championship"])
}

fn is_chesscom_int_site(site: &str) -> bool {
    let tokens = ascii_tokens(site);
    let has_int = tokens.iter().any(|t| t == "int");
    let has_chesscom = tokens.iter().any(|t| t == "chesscom")
        || contains_token_subslice(&tokens, &["chess", "com"]);
    has_int && has_chesscom
}

fn has_tournament_keyword(event: &str) -> bool {
    let tokens = ascii_tokens(event);
    for t in &tokens {
        match t.as_str() {
            "tournament" | "championship" | "league" | "cup" | "arena" | "swiss" | "qualifier"
            | "playoff" | "final" | "open" | "tuesday" | "kings" | "grandprix" => return true,
            _ => {}
        }
    }
    contains_token_subslice(&tokens, &["grand", "prix"])
}

/// Determine whether a game is an online (internet) game.
///
/// Covers Lichess/Chess.com servers, Tornelo, and generic online markers
/// (`lichess`, `chess.com`, `chessabc`, `int`, `internet`, `online`). Used by
/// the "Exclude online games" prep toggle and by time-control classification.
pub fn is_online_game(event: &str, site: &str) -> bool {
    looks_online(event, site)
}

/// Determine whether a game belongs to a Chess.com online tournament that
/// should be excluded from serious opening preparation.
///
/// Kept for backwards compatibility; preparation filtering now uses
/// [`is_online_game`] so every online game can be excluded with one toggle.
/// Returns `true` only for Chess.com tournament events (Titled Tuesday, Arena
/// Kings, Speed/Bullet Chess Championship, Pro Chess League, or `Site`
/// `Chess.com INT` games whose event carries tournament keywords). Ordinary
/// online account games — even when their `Site` mentions Chess.com — are
/// kept, so user-added online accounts are never filtered out by this check.
/// Physical OTB tournaments sponsored by Chess.com (e.g.
/// `Chess.com Isle of Man International` with Site `Douglas, Isle of Man`)
/// are also kept.
pub fn is_chesscom_tournament_game(event: &str, site: &str) -> bool {
    let site_trimmed = site.trim();
    let event_trimmed = event.trim();

    // 1. Named Chess.com tournament events, wherever they were reported.
    if is_chesscom_tournament_event_name(event_trimmed) {
        return true;
    }

    // 2. Chess.com INT site with an event that reads like a tournament.
    if is_chesscom_int_site(site_trimmed) && has_tournament_keyword(event_trimmed) {
        return true;
    }

    false
}

/// Broad time-control bucket for preparation filtering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimeControlClass {
    Classical,
    #[default]
    Rapid,
    Blitz,
    Bullet,
}

/// True when an event name clearly denotes a non-classical format (rapid,
/// blitz, bullet, Freestyle/Chess960, Armageddon, blindfold, or simul).
pub fn is_non_classical_event(event: &str) -> bool {
    if matches!(
        tc_from_event_keywords(event),
        Some(TimeControlClass::Rapid | TimeControlClass::Blitz | TimeControlClass::Bullet)
    ) {
        return true;
    }
    let lower = event.to_ascii_lowercase();
    lower.contains("freestyle")
        || lower.contains("960")
        || lower.contains("armageddon")
        || lower.contains("blindfold")
        || lower.contains("simul")
}

fn tc_from_event_keywords(event: &str) -> Option<TimeControlClass> {
    let lower = event.to_ascii_lowercase();
    if lower.contains("bullet") {
        Some(TimeControlClass::Bullet)
    } else if lower.contains("blitz") || lower.contains("titled tuesday") {
        Some(TimeControlClass::Blitz)
    } else if lower.contains("rapid")
        || lower.contains("schnellschach")
        || lower.contains("schnellturnier")
        || lower.contains("schnell-em")
        || lower.contains("schnell-wm")
        || lower.contains("active chess")
        || lower.contains("aktivschach")
        || lower.contains("semirapid")
        || lower.contains("semi-rapid")
    {
        Some(TimeControlClass::Rapid)
    } else if lower.contains("classical")
        || lower.contains("standard")
        || lower.contains("langzeit")
        || lower.contains("bundesliga")
        || lower.contains("oberliga")
        || lower.contains("landesliga")
        || lower.contains("bezirksliga")
        || lower.contains("kreisliga")
        || lower.contains("verbandsliga")
    {
        Some(TimeControlClass::Classical)
    } else {
        None
    }
}

fn looks_online(event: &str, site: &str) -> bool {
    let hay = format!("{event} {site}").to_ascii_lowercase();
    // Covers Lichess / Chess.com servers plus named online series and the
    // generic markers used by online PGN exports.
    for needle in [
        "lichess",
        "chess.com",
        "chesscom",
        "chessabc",
        "titled tuesday",
        "arena kings",
        "speed chess",
        "pro chess league",
        "bullet chess championship",
        "tornelo",
        "internet",
        "online",
        " chess.com int",
    ] {
        if hay.contains(needle) {
            return true;
        }
    }
    let site_t = site.trim().to_ascii_lowercase();
    if site_t == "?" || site_t == "int" || site_t == "internet" || site_t == "online" {
        // Bare online marker with no physical venue. A named OTB event with a
        // real venue (e.g. `Wijk aan Zee`) does not match here because the
        // combined haystack check above already ran; this catches exports that
        // only carry the marker.
        if event.trim().is_empty() || event.trim() == "?" {
            return true;
        }
    }
    // Chess.com tournament events per the detector above also count.
    is_chesscom_tournament_game(event, site)
}

