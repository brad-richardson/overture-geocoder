//! One tokenizer for both build and query, so the two can never disagree.

use std::sync::atomic::{AtomicBool, Ordering};

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Scripts written without spaces between words: indexed as character bigrams
/// so any substring of two or more characters is searchable.
fn is_unspaced_script(character: char) -> bool {
    matches!(character as u32,
        0x0E00..=0x0E7F      // Thai
        | 0x0E80..=0x0EFF    // Lao
        | 0x1000..=0x109F    // Myanmar
        | 0x1780..=0x17FF    // Khmer
        | 0x3040..=0x30FF    // Hiragana, Katakana
        | 0x3400..=0x4DBF    // CJK extension A
        | 0x4E00..=0x9FFF    // CJK unified
        | 0xF900..=0xFAFF    // CJK compatibility
        | 0x20000..=0x2FA1F  // CJK extensions B+
    )
}

/// Letters NFKD leaves intact but users type as plain ASCII.
fn fold_letter(character: char, out: &mut String) {
    match character {
        'ø' => out.push('o'),
        'ł' => out.push('l'),
        'đ' | 'ð' => out.push('d'),
        'ı' => out.push('i'),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'ß' => out.push_str("ss"),
        'þ' => out.push_str("th"),
        'ς' => out.push('σ'),
        other => out.push(other),
    }
}

/// Whether a token came from a script written without spaces (it is then a
/// character n-gram, not a word).
pub fn is_gram(token: &str) -> bool {
    token.chars().next().is_some_and(is_unspaced_script)
}

/// Whether words that are written several ways are kept under one form
/// (index v9 on, `"forms": 2` in `meta.json`): "5th", "Fifth" and "05TH" as
/// "5", a street type as its one short or long form, "Müller" also as
/// "mueller". Set once, by the build or when an index is opened; a process
/// builds or serves one index.
static ONE_FORM: AtomicBool = AtomicBool::new(false);

pub fn set_one_form(on: bool) {
    ONE_FORM.store(on, Ordering::Relaxed);
}

pub fn one_form() -> bool {
    ONE_FORM.load(Ordering::Relaxed)
}

/// Stands, inside the tokenizer only, for the two dots of ä, ö and ü.
const UMLAUT: char = '\u{e000}';

const ORDINAL_WORDS: [&str; 27] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "thirtieth",
    "fortieth",
    "fiftieth",
    "sixtieth",
    "seventieth",
    "eightieth",
    "ninetieth",
];
const TENS_WORDS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// The number an ordinal word stands for: "fifth" 5, "twentieth" 20.
fn ordinal_word(token: &str) -> Option<u32> {
    let at = ORDINAL_WORDS.iter().position(|word| *word == token)? as u32;
    Some(if at < 19 { at + 1 } else { (at - 17) * 10 })
}

/// The one form a word is kept under where it is written several ways, or
/// `None` if it has only the one. Beyond `abbreviation`, which every index
/// has.
/// TRIAL ONLY (PROTO_SAINTS=1, at build and at query time alike): "San",
/// "Santa", "Santo", "São" and "Sant" as the one word "st".
fn join_saints() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PROTO_SAINTS").is_some())
}

fn one_form_of(token: &str) -> Option<String> {
    // "5th", "42nd", "05TH".
    let digits = token.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
    if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        let number: u32 = digits.parse().ok()?;
        return (number > 0 && matches!(&token[digits.len()..], "st" | "nd" | "rd" | "th"))
            .then(|| number.to_string());
    }
    if let Some(number) = ordinal_word(token) {
        return Some(number.to_string());
    }
    let word = match token {
        "str" => "st",
        "sankt" | "sint" | "sainte" | "ste" => "st",
        "av" | "avda" => "ave",
        "bd" => "blvd",
        "chemin" => "ch",
        "route" => "rte",
        "impasse" => "imp",
        "all" => "allee",
        "pza" | "plz" => "plaza",
        "ctra" => "carretera",
        "pso" => "paseo",
        "cl" | "carrer" => "calle",
        "avinguda" => "ave",
        "passeig" => "paseo",
        "placa" => "plaza",
        // Measured, not on: see docs/plans/2026-12-22-v2-index-v9-trial.md.
        "san" | "santa" | "santo" | "sao" | "sant" if join_saints() => "st",
        "sta" | "sto" if join_saints() => "st",
        "tv" => "travessa",
        "al" => "alameda",
        "rod" => "rodovia",
        "estr" => "estrada",
        "pzza" => "piazza",
        "priv" => "privada",
        "cda" => "cerrada",
        "sta" => "santa",
        "sto" => "santo",
        _ => {
            // "Herderstraße", "Scherpakkerstraat", "Herderstr.": one word
            // with the street type at its end.
            return ["strasse", "straat"]
                .iter()
                .find_map(|ending| token.strip_suffix(ending))
                .filter(|stem| stem.len() >= 3 && token.is_ascii())
                .map(|stem| format!("{stem}str"));
        }
    };
    Some(word.to_string())
}

/// A run of tokens as `tokenize_query` would give them now: for tokens put
/// together by hand ("fifth" in place of "5th").
pub fn in_one_form(tokens: &[String]) -> Vec<String> {
    if !one_form() {
        return tokens.to_vec();
    }
    fold_forms(tokens.to_vec(), Side::Query, true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Index,
    Query,
}

/// Tokens a record is indexed under.
///
/// NFKD, lowercase, combining marks dropped, a few undecomposable Latin
/// letters folded. Apostrophes join rather than split ("McDonald's" is
/// `mcdonalds`), and "&" and the word "and" both vanish, so the corpus
/// spelling and the typed spelling of a name produce the same tokens. A run
/// of single letters ("G.a.m.o", "H&M") is also indexed joined (`gamo`,
/// `hm`). Unspaced scripts are indexed as character bigrams and trigrams.
pub fn tokenize(value: &str) -> Vec<String> {
    tokens_for(value, Side::Index)
}

/// Tokens a query asks for: the most selective form of each piece. A run of
/// single letters becomes only its joined form, and an unspaced run of three
/// or more characters becomes only its trigrams. Every token returned here is
/// one `tokenize` would have indexed for the same text.
pub fn tokenize_query(value: &str) -> Vec<String> {
    tokens_for(value, Side::Query)
}

/// The words as they are written, folded but not brought to one form:
/// "Belvédèrestraat" and "Belvederestraße" differ here.
pub fn tokens_as_written(value: &str) -> Vec<String> {
    tokens_with(value, Side::Query, false)
}

fn tokens_for(value: &str, side: Side) -> Vec<String> {
    tokens_with(value, side, one_form())
}

fn folded_text(value: &str, side: Side, one_form: bool) -> String {
    let mut folded = String::with_capacity(value.len());
    for character in value.nfkd().flat_map(char::to_lowercase) {
        if is_combining_mark(character) || matches!(character, '\'' | '\u{2019}' | '\u{02BC}') {
            // "Müller" is also typed "Mueller": remember where the dots were.
            if one_form
                && side == Side::Index
                && character == '\u{308}'
                && folded.ends_with(['a', 'o', 'u'])
            {
                folded.push(UMLAUT);
            }
            continue;
        }
        fold_letter(character, &mut folded);
    }
    folded
}

/// Preserve literal word beginnings (including partial unspaced names).
/// Expanding an abbreviation while typing would turn "St" into a complete word.
pub(crate) fn prefix_key(value: &str) -> String {
    folded_text(value, Side::Query, false)
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn tokens_with(value: &str, side: Side, one_form: bool) -> Vec<String> {
    let folded = folded_text(value, side, one_form);
    // First pass: words and unspaced runs, in order.
    enum Piece {
        Word(String),
        Run(Vec<char>),
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut word = String::new();
    let mut run: Vec<char> = Vec::new();
    for character in folded.chars() {
        if is_unspaced_script(character) {
            if !word.is_empty() {
                pieces.push(Piece::Word(std::mem::take(&mut word)));
            }
            run.push(character);
        } else {
            if !run.is_empty() {
                pieces.push(Piece::Run(std::mem::take(&mut run)));
            }
            if character.is_alphanumeric() || (character == UMLAUT && !word.is_empty()) {
                word.push(character);
            } else if !word.is_empty() {
                pieces.push(Piece::Word(std::mem::take(&mut word)));
            }
        }
    }
    if !word.is_empty() {
        pieces.push(Piece::Word(word));
    }
    if !run.is_empty() {
        pieces.push(Piece::Run(run));
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut singles: Vec<String> = Vec::new();
    let flush_singles = |singles: &mut Vec<String>, tokens: &mut Vec<String>| {
        match singles.len() {
            0 => {}
            1 => tokens.push(singles[0].clone()),
            _ => {
                if side == Side::Index {
                    tokens.extend(singles.iter().cloned());
                }
                tokens.push(singles.concat());
            }
        }
        singles.clear();
    };
    for piece in pieces {
        match piece {
            Piece::Word(word) if word.chars().filter(|ch| *ch != UMLAUT).count() == 1 => {
                singles.push(word.replace(UMLAUT, ""));
            }
            Piece::Word(word) => {
                flush_singles(&mut singles, &mut tokens);
                tokens.push(word);
            }
            Piece::Run(run) => {
                flush_singles(&mut singles, &mut tokens);
                match run.len() {
                    1 => tokens.push(run[0].to_string()),
                    2 => tokens.push(run.iter().collect()),
                    _ => {
                        if side == Side::Index {
                            tokens
                                .extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
                        }
                        tokens.extend(
                            run.windows(3)
                                .map(|triple| triple.iter().collect::<String>()),
                        );
                    }
                }
            }
        }
    }
    flush_singles(&mut singles, &mut tokens);
    if tokens.len() > 1 {
        tokens.retain(|token| token != "and");
    }
    fold_forms(tokens, side, one_form)
}

/// "Main St" and "Main Street" are one name. A query asks for the one form
/// only; a record is indexed under both, so the form as written can still
/// be completed by typeahead and corrected as a typo.
fn fold_forms(tokens: Vec<String>, side: Side, one_form: bool) -> Vec<String> {
    let mut folded = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while at < tokens.len() {
        let token = &tokens[at];
        at += 1;
        // The word without its dots, and (for a record) with "e" for them.
        let (plain, spelled) = if token.contains(UMLAUT) {
            (token.replace(UMLAUT, ""), Some(token.replace(UMLAUT, "e")))
        } else {
            (token.clone(), None)
        };
        // "Twenty-First": two words for one number.
        let pair = (one_form && TENS_WORDS.contains(&plain.as_str()))
            .then(|| tokens.get(at))
            .flatten()
            .and_then(|next| Some((next, ordinal_word(next).filter(|ones| *ones < 10)?)));
        if let Some((next, ones)) = pair {
            let tens = TENS_WORDS.iter().position(|word| *word == plain).unwrap() as u32;
            if side == Side::Index {
                folded.push(plain);
                folded.push(next.clone());
            }
            folded.push(((tens + 2) * 10 + ones).to_string());
            at += 1;
            continue;
        }
        let short = abbreviation(&plain)
            .map(str::to_string)
            .or_else(|| one_form.then(|| one_form_of(&plain)).flatten());
        match short {
            Some(short) => {
                if side == Side::Index {
                    folded.push(plain);
                }
                folded.push(short);
            }
            None => folded.push(plain),
        }
        if side == Side::Index {
            folded.extend(spelled);
        }
    }
    folded
}

/// The usual short form of a street-type word (and of "saint" and "mount",
/// which meet the same abbreviations in names).
fn abbreviation(token: &str) -> Option<&'static str> {
    Some(match token {
        "street" | "strasse" | "straße" => "st",
        "saint" => "st",
        "avenue" | "avenida" => "ave",
        "road" => "rd",
        "drive" => "dr",
        "boulevard" => "blvd",
        "lane" => "ln",
        "court" => "ct",
        "place" => "pl",
        "highway" => "hwy",
        "square" => "sq",
        "terrace" => "ter",
        "parkway" => "pkwy",
        "circle" => "cir",
        "mount" => "mt",
        _ => return None,
    })
}

/// Whether the text ends inside a word (no trailing separator), i.e. the last
/// token may be an unfinished prefix.
pub fn ends_mid_word(value: &str) -> bool {
    value.chars().last().is_some_and(char::is_alphanumeric)
}

/// Stable 64-bit hash (FNV-1a with a final mix). Stored in the index, so it
/// must never change without a rebuild.
pub fn hash64(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51afd7ed558ccd);
    hash ^ (hash >> 33)
}

/// The three Bloom bits a token sets in a 64-bit name signature.
pub fn signature_bits(token: &str) -> u64 {
    let hash = hash64(token);
    (1 << (hash & 63)) | (1 << ((hash >> 6) & 63)) | (1 << ((hash >> 12) & 63))
}

/// First `count` characters of a token, or `None` if it is shorter.
pub fn char_prefix(token: &str, count: usize) -> Option<&str> {
    let mut indices = token.char_indices();
    match indices.nth(count) {
        Some((end, _)) => Some(&token[..end]),
        None => (token.chars().count() == count).then_some(token),
    }
}

/// The bit a token's first two characters set in the 32-bit prefix signature.
pub fn prefix2_bit(token: &str) -> u32 {
    char_prefix(token, 2).map_or(0, |prefix| 1 << (hash64(prefix) >> 20 & 31))
}

/// The bit a token's first three characters set in the prefix signature.
pub fn prefix3_bit(token: &str) -> u32 {
    char_prefix(token, 3).map_or(0, |prefix| 1 << (hash64(prefix) >> 28 & 31))
}

/// Dictionary key of the list of records with a name word starting with
/// these three characters.
pub fn prefix3_term(token: &str) -> Option<String> {
    char_prefix(token, 3).map(|prefix| format!("\u{1}{prefix}"))
}

/// In a three-letter prefix list, an entry's 32-bit prefix signature says
/// how its word goes on: one bit each for the word's first four, five and
/// six letters, and one for the whole word. "moz" lists Mozart beside
/// Mozambique; these bits tell them apart without reading a record.
pub fn continuation_bits(token: &str) -> u32 {
    let mut bits = whole_word_bit(token);
    for letters in 4..=6 {
        if let Some(prefix) = char_prefix(token, letters) {
            bits |= 1 << (hash64(prefix) >> 20 & 31);
        }
    }
    bits
}

/// The bits a word must have set to begin with what was typed.
pub fn typed_continuation_bits(typed: &str) -> u32 {
    let mut bits = 0;
    for letters in 4..=6 {
        if let Some(prefix) = char_prefix(typed, letters) {
            bits |= 1 << (hash64(prefix) >> 20 & 31);
        }
    }
    bits
}

/// The bit that says a prefix-list entry's word is exactly this one.
pub fn whole_word_bit(token: &str) -> u32 {
    1 << (hash64(token) >> 28 & 31)
}

/// Dictionary key of the list of records whose name has these two words
/// side by side. A name made only of common words ("Best Breakfast Inc") has
/// no rare word to drive from, but its word pairs are rare.
pub fn pair_term(left: &str, right: &str) -> String {
    format!("\u{3}{left} {right}")
}

/// The dictionary term of a postcode (index v9): apart from the words, so
/// that half a million postcodes are not among the words that complete
/// "10", and are not "corrected" into one another as typos.
pub fn postcode_term(code: &str) -> String {
    format!("\u{4}{code}")
}

/// Whether a dictionary term is a real word (not a prefix, pair or postcode
/// list key).
pub fn is_word_term(term: &str) -> bool {
    !term.starts_with(['\u{1}', '\u{2}', '\u{3}', '\u{4}']) && !is_gram(term)
}

/// The token itself and every single-character deletion of it: two tokens
/// within one edit (insert, delete, substitute, or adjacent swap) of each
/// other always share at least one of these.
pub fn deletion_keys(token: &str) -> Vec<u64> {
    let characters: Vec<char> = token.chars().collect();
    let mut keys = vec![hash64(token)];
    for skip in 0..characters.len() {
        let variant: String = characters
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != skip)
            .map(|(_, character)| *character)
            .collect();
        keys.push(hash64(&variant));
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// 16-bit hash of a region code's suffix ("ma" of US-MA), as stored in a
/// division's entry. Never zero.
pub fn region_code_hash(suffix: &str) -> u16 {
    ((hash64(&suffix.to_lowercase()) >> 24) as u16).max(1)
}

/// 8-bit hash of a country code, as stored in every entry. Never zero.
pub fn country_code_hash(code: &str) -> u8 {
    ((hash64(&code.to_lowercase()) >> 40) as u8).max(1)
}

/// 64-bit key of a locality's token sequence in the locality directory.
pub fn locality_key(tokens: &[String]) -> u64 {
    hash64(&tokens.join(" "))
}

/// 16-bit hash of a locality's token sequence. Zero means "no locality".
pub fn locality_hash(tokens: &[String]) -> u16 {
    if tokens.is_empty() {
        return 0;
    }
    let hash = (hash64(&tokens.join(" ")) >> 16) as u16;
    hash.max(1)
}

/// Damerau-Levenshtein distance, or `None` once it exceeds `limit`.
pub fn edit_distance_within(left: &str, right: &str, limit: usize) -> Option<usize> {
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut previous2: Vec<usize> = vec![0; b.len() + 1];
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut current = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(previous2[j - 2] + 1);
            }
            current[j] = best;
        }
        previous2 = previous;
        previous = current;
    }
    let distance = previous[b.len()];
    (distance <= limit).then_some(distance)
}

#[cfg(test)]
mod form_tests {
    use super::*;

    fn index(value: &str) -> Vec<String> {
        tokens_with(value, Side::Index, true)
    }

    fn query(value: &str) -> Vec<String> {
        tokens_with(value, Side::Query, true)
    }

    #[test]
    fn numbered_streets_have_one_form() {
        for written in ["5th Avenue", "Fifth Ave", "05TH AVE", "5 Av"] {
            assert_eq!(query(written), ["5", "ave"], "{written}");
        }
        assert_eq!(index("Fifth Avenue"), ["fifth", "5", "avenue", "ave"]);
        assert_eq!(query("Twenty-First Street"), ["21", "st"]);
        assert_eq!(index("Twenty First St"), ["twenty", "first", "21", "st"]);
        assert_eq!(query("East 42nd St"), ["east", "42", "st"]);
        // Not a number with an ending.
        assert_eq!(query("1234th"), ["1234th"]);
        assert_eq!(query("Twenty Main"), ["twenty", "main"]);
    }

    #[test]
    fn street_types_have_one_form() {
        assert_eq!(query("Herderstraße 3"), ["herderstr", "3"]);
        assert_eq!(query("Herderstr. 3"), ["herderstr", "3"]);
        assert_eq!(
            index("Scherpakkerstraat"),
            ["scherpakkerstraat", "scherpakkerstr"]
        );
        assert_eq!(query("Av. de la Paz"), query("Avenida de la Paz"));
        assert_eq!(query("Bd Voltaire"), query("Boulevard Voltaire"));
        assert_eq!(query("Sankt Johann"), query("St. Johann"));
        assert_eq!(query("Sta. Maria"), query("Santa Maria"));
        assert_eq!(query("San Jose"), ["san", "jose"]);
    }

    #[test]
    fn umlauts_are_also_spelled_out() {
        assert_eq!(index("Müller"), ["muller", "mueller"]);
        assert_eq!(query("Müller"), ["muller"]);
        assert_eq!(query("Mueller"), ["mueller"]);
        assert_eq!(index("Königsallee"), ["konigsallee", "koenigsallee"]);
        assert_eq!(index("Ö"), ["o"]);
        // Other marks leave nothing behind, and nothing changes without
        // the switch.
        assert_eq!(index("Café"), ["cafe"]);
        assert_eq!(
            tokens_with("Müller Fifth", Side::Index, false),
            ["muller", "fifth"]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_and_corpus_spellings_agree() {
        assert_eq!(tokenize("McDonald's"), tokenize("mcdonalds"));
        assert_eq!(
            tokenize("Bed Bath & Beyond"),
            tokenize("bed bath and beyond")
        );
        assert_eq!(tokenize("Ørsted"), tokenize("orsted"));
        assert_eq!(tokenize("Škoda Muzeum"), vec!["skoda", "muzeum"]);
        assert_eq!(tokenize("Monte-Carlo"), vec!["monte", "carlo"]);
    }

    #[test]
    fn unspaced_scripts_become_bigrams() {
        assert_eq!(
            tokenize_query("東京タワー"),
            vec!["東京タ", "京タワ", "タワー"]
        );
        assert_eq!(tokenize("東京タワー").len(), 4 + 3);
        for token in tokenize_query("なごみ屋 岡崎市") {
            assert!(tokenize("なごみ屋 岡崎市").contains(&token));
        }
    }

    #[test]
    fn single_letters_are_also_joined() {
        assert_eq!(tokenize_query("G.a.m.o"), vec!["gamo"]);
        assert_eq!(tokenize_query("H&M"), vec!["hm"]);
        assert!(tokenize("H&M").contains(&"hm".to_string()));
        assert_eq!(
            tokenize_query("Vitamin C Shop"),
            vec!["vitamin", "c", "shop"]
        );
    }

    #[test]
    fn street_types_meet_their_abbreviations() {
        assert_eq!(tokenize_query("Main Street"), tokenize_query("main st"));
        assert_eq!(tokenize("Main Street"), vec!["main", "street", "st"]);
        assert_eq!(tokenize_query("Saint Mary's"), tokenize_query("St. Marys"));
    }

    #[test]
    fn one_edit_shares_a_deletion_key() {
        for (typed, real) in [
            ("eudgo", "edugo"),
            ("kosk", "kiosk"),
            ("filgo", "filho"),
            ("hytco", "hutco"),
        ] {
            let typed_keys = deletion_keys(typed);
            assert!(
                deletion_keys(real)
                    .iter()
                    .any(|key| typed_keys.contains(key)),
                "{typed}"
            );
        }
    }

    #[test]
    fn edit_distance_counts_a_swap_as_one() {
        assert_eq!(edit_distance_within("eudgo", "edugo", 1), Some(1));
        assert_eq!(edit_distance_within("kosk", "kiosk", 1), Some(1));
        assert_eq!(edit_distance_within("filgo", "filho", 1), Some(1));
        assert_eq!(edit_distance_within("abcdef", "abxyef", 1), None);
    }
}
