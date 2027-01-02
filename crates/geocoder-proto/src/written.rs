//! How people write addresses, as opposed to how the data stores them:
//! short street types ("Str.", "Av.", "C/"), a postcode before the town,
//! "12 bis" for "12bis", a Japanese address written large to small without
//! spaces. All of it works on the query; the index is as it was.

/// A 4 or 5 digit word that is a postcode written before the town
/// ("Klausdorfer Straße 87a, 24161 Altenholz", "26bis Rue Gambetta, 77230
/// Saint-Mard", "Plein de Mate 20, 4564 CG Sint Jansteen") is left out: the
/// index has no postcodes, and the town says where.
///
/// Only where it cannot be the house number or part of the street name: not
/// the first or last word, and straight after the house number or a comma
/// (five digits: also when the query began with the house number). "Rue du 8
/// Mai 1945" and "Rua 15 de Novembro 1500" stay whole.
///
/// `kept_at_end`: the index has postcodes (v9), and one that ends the query
/// ("Keizersgracht 109, 1015 CJ") is what says where: it stays.
pub fn without_postcode(text: &str, kept_at_end: bool) -> Option<String> {
    split_postcode(text, kept_at_end).map(|(text, _)| text)
}

/// Keep the skipped token for checking the final house, even when the town
/// is a better index key than the postcode.
pub(crate) fn split_postcode(text: &str, kept_at_end: bool) -> Option<(String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let digits = |word: &str| {
        let bare = word.trim_matches(|ch: char| !ch.is_alphanumeric());
        (!bare.is_empty() && bare.chars().all(|ch| ch.is_ascii_digit())).then_some(bare.len())
    };
    // A house number begins with a digit ("87a,"); "Pp3/Pib" is not one.
    let has_digit = |word: &str| word.starts_with(|ch: char| ch.is_ascii_digit());
    for at in 1..words.len().saturating_sub(1) {
        let word = words[at].trim_matches(|ch: char| !ch.is_alphanumeric());
        let previous = words[at - 1];
        let after_number_or_comma = has_digit(previous) || previous.ends_with(',');
        // Dutch: "4564 CG" or "4564CG".
        let dutch_joined = word.len() == 6
            && word.is_ascii()
            && word[..4].chars().all(|ch| ch.is_ascii_digit())
            && word[4..].chars().all(|ch| ch.is_ascii_alphabetic());
        let dutch_split = digits(words[at]) == Some(4)
            && at + 2 < words.len()
            && words[at + 1].len() == 2
            && words[at + 1].chars().all(|ch| ch.is_ascii_uppercase());
        let drop = match digits(words[at]) {
            _ if dutch_joined && after_number_or_comma => 1,
            _ if dutch_split && after_number_or_comma => 2,
            Some(5) if after_number_or_comma || has_digit(words[0]) => 1,
            Some(4) if after_number_or_comma => 1,
            _ => 0,
        };
        let ends_there = at + 2 == words.len()
            && words[at + 1].len() == 2
            && words[at + 1].chars().all(|ch| ch.is_ascii_alphabetic());
        if drop > 0 && kept_at_end && ends_there {
            return None;
        }
        if drop > 0 {
            let kept: Vec<&str> = words[..at]
                .iter()
                .chain(&words[at + drop..])
                .copied()
                .collect();
            return Some((
                kept.join(" "),
                crate::numbers::postcode_key(&words[at..at + drop].concat()),
            ));
        }
    }
    None
}

/// Restrict these readings to an explicit country and a comma-delimited
/// locality. "CA" and "CO" alone could equally well be US states.
pub(crate) struct LocalAddress<'a> {
    pub text: String,
    pub country: &'static str,
    pub postcode: Option<String>,
    pub parts: Option<Multipart<'a>>,
}

pub(crate) struct Multipart<'a> {
    pub street: &'a str,
    pub number: String,
}

fn digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit())
}

/// Canonicalize the country only when we recognize an address form that
/// needs it. Leave ordinary place names and street searches alone.
pub(crate) fn local_address(text: &str) -> Option<LocalAddress<'_>> {
    let (address, rest) = text.split_once(',')?;
    let (town, suffix) = rest.rsplit_once(',')?;
    let country = match suffix.trim().to_ascii_uppercase().as_str() {
        "CO" | "COLOMBIA" => "CO",
        "SK" | "SLOVAKIA" | "SLOVENSKO" => "SK",
        "CA" | "CANADA" => "CA",
        "BR" | "BRAZIL" | "BRASIL" => "BR",
        "LT" | "LITHUANIA" | "LIETUVA" => "LT",
        "EE" | "ESTONIA" | "EESTI" => "EE",
        "CH" | "SWITZERLAND" | "SCHWEIZ" | "SUISSE" | "SVIZZERA" => "CH",
        "NL" | "NETHERLANDS" | "NEDERLAND" => "NL",
        "AU" | "AUSTRALIA" => "AU",
        "JP" | "JAPAN" | "日本" => "JP",
        _ => return None,
    };
    let address = address.trim();
    let town = town.trim();
    if town.is_empty() || !address.chars().any(|c| fold_digit(c).is_ascii_digit()) {
        return None;
    }
    let parts = multipart(address, country);
    let code = local_postcode(town, country);
    if parts.is_none() && code.is_none() {
        return None;
    }
    // Run the existing numeric and Dutch postcode parser on the canonical
    // spelling too. Preserve the street, even when it contains numbers.
    let (text, postcode) = if let Some((place, code)) = code {
        (format!("{address}, {place}, {country}"), Some(code))
    } else {
        let canonical = format!("{address}, {town}, {country}");
        match split_postcode(&canonical, true) {
            Some((text, code))
                if text
                    .strip_prefix(address)
                    .is_some_and(|suffix| suffix.starts_with(',')) =>
            {
                (text, Some(code))
            }
            _ => (canonical, None),
        }
    };
    Some(LocalAddress {
        text,
        country,
        postcode,
        parts,
    })
}

/// A postcode immediately before or after the town, with an explicit
/// country following it. Keep the code for validation on the actual row.
fn local_postcode(town: &str, country: &str) -> Option<(String, String)> {
    if !matches!(country, "CA" | "BR" | "LT") {
        return None;
    }
    let words: Vec<_> = town.split_whitespace().collect();
    for count in 1..=2 {
        if words.len() <= count {
            break;
        }
        for start in [0, words.len() - count] {
            let parts = &words[start..start + count];
            let raw = parts.concat();
            let word = raw.trim_end_matches(',');
            let valid = match country {
                "CA" => {
                    (count == 1 || parts[0].len() == 3)
                        && word.len() == 6
                        && word.bytes().enumerate().all(|(i, b)| {
                            if i % 2 == 0 {
                                b.is_ascii_alphabetic()
                            } else {
                                b.is_ascii_digit()
                            }
                        })
                }
                "BR" if count == 1 => {
                    (word.len() == 8 && digits(word))
                        || word.split_once('-').is_some_and(|(a, b)| {
                            a.len() == 5 && b.len() == 3 && digits(a) && digits(b)
                        })
                }
                "LT" if count == 1 => word.split_once('-').is_some_and(|(a, b)| {
                    a.eq_ignore_ascii_case("LT") && b.len() == 5 && digits(b)
                }),
                _ => false,
            };
            if valid {
                let rest = if start == 0 {
                    &words[count..]
                } else {
                    &words[..start]
                };
                let place = rest.join(" ");
                let place = place.trim_matches(',').trim();
                if !place.is_empty() {
                    return Some((place.to_string(), crate::numbers::postcode_key(word)));
                }
            }
        }
    }
    None
}

fn numbered(part: &str, max: usize) -> bool {
    let stem = part
        .strip_suffix(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(part);
    digits(stem) && stem.len() <= max
}

fn multipart<'a>(address: &'a str, country: &str) -> Option<Multipart<'a>> {
    if country == "JP" {
        return japanese_parts(address);
    }
    let (before, last) = address.rsplit_once(char::is_whitespace)?;
    let before = before.trim_end();
    if country == "CO" {
        // Overture separates the two house components with a space.
        // Accept a hash and dash only with the same numbered street grammar.
        let (street, first, second) = if let Some((street, house)) = address.rsplit_once('#') {
            let (first, second) = house.trim().split_once('-')?;
            (street.trim_end(), first, second)
        } else {
            let (street, first) = before.rsplit_once(char::is_whitespace)?;
            (street, first, last)
        };
        let mut tokens = street.split_whitespace();
        let kind = tokens.next()?.to_ascii_uppercase();
        if !matches!(kind.as_str(), "CL" | "KR" | "DG" | "AV" | "TV")
            || !numbered(tokens.next()?, 3)
            || tokens
                .next()
                .is_some_and(|d| !matches!(d.to_ascii_uppercase().as_str(), "S" | "N" | "E" | "O"))
            || tokens.next().is_some()
            || !numbered(first, 3)
            || !digits(second)
            || second.len() > 3
        {
            return None;
        }
        return Some(Multipart {
            street: street.trim_end(),
            number: format!("{first} {second}"),
        });
    }
    // The tokenizer joins runs of initials. In "Saulės g. 5" the g and
    // the single digit belong to different fields.
    if country == "LT" {
        let suffix = before.split_whitespace().last()?;
        return (matches!(suffix.to_ascii_lowercase().as_str(), "g." | "a.")
            && last.len() == 1
            && digits(last))
        .then_some(Multipart {
            street: before,
            number: last.to_string(),
        });
    }
    if country == "AU" {
        let (first, street) = address.split_once(char::is_whitespace)?;
        if separated(first, country) {
            return Some(Multipart {
                street: street.trim_start(),
                number: first.to_string(),
            });
        }
    }
    separated(last, country).then(|| Multipart {
        street: before,
        number: last.to_string(),
    })
}

/// Without an explicit country we do not add a reading. If the usual
/// tokenization already found a candidate, retain the punctuation for
/// verification. The street can touch the number in Japanese.
pub(crate) fn unqualified_number(text: &str, country: &str) -> Option<String> {
    if !matches!(country, "CO" | "SK" | "EE" | "AU" | "NL" | "CH" | "JP") {
        return None;
    }
    let head = text.split(',').next()?.trim();
    if let Some(parts) = multipart(head, country) {
        return Some(parts.number);
    }
    // The locality may follow without a comma. Preserve a separated
    // number even when the tokenizer has already joined its components.
    for word in head.split_whitespace() {
        if separated(word, country) {
            return Some(word.to_string());
        }
        if country == "JP" {
            let number = japanese_suffix(word);
            if separated(&number, country) {
                return Some(number);
            }
        }
    }
    None
}

/// A compact query must not select a source row
/// with two distinct numeric components just because its key is the same.
pub(crate) fn separated(number: &str, country: &str) -> bool {
    let separator = match country {
        "SK" | "EE" => '/',
        "CH" => '.',
        "NL" | "JP" | "AU" => '-',
        "CO" => ' ',
        _ => return false,
    };
    let Some((left, right)) = number.split_once(separator) else {
        return false;
    };
    match country {
        "CO" => numbered(left, 3) && digits(right) && right.len() <= 3,
        "SK" => digits(left) && left.len() <= 6 && numbered(right, 5),
        "JP" => digits(left) && digits(right) && left.len() <= 6 && right.len() <= 6,
        "NL" => {
            numbered(left, 6)
                && right.len() <= 6
                && right.bytes().all(|b| b.is_ascii_alphanumeric())
                && right.bytes().any(|b| b.is_ascii_digit())
        }
        _ => numbered(left, 6) && numbered(right, 6),
    }
}

fn japanese_char(ch: char) -> char {
    match ch {
        '－' | 'ー' | '‐' | '−' | '―' | '—' | '–' => '-',
        other => fold_digit(other),
    }
}

/// In both query orders the number can touch the street. Split before
/// tokenization, which otherwise turns the two single digits in 6-5 into 65.
fn japanese_street(address: &str) -> &str {
    address.trim_end_matches(|ch: char| {
        let ch = japanese_char(ch);
        ch.is_ascii_digit() || ch == '-'
    })
}

fn japanese_suffix(address: &str) -> String {
    address[japanese_street(address).len()..]
        .chars()
        .map(japanese_char)
        .collect()
}

fn japanese_parts(address: &str) -> Option<Multipart<'_>> {
    let street = japanese_street(address).trim_end();
    let number = japanese_suffix(address);
    (!street.is_empty() && separated(&number, "JP")).then_some(Multipart { street, number })
}

pub(crate) fn native_japanese(rewritten: &str) -> Option<LocalAddress<'_>> {
    let (address, town) = rewritten.split_once(' ')?;
    Some(LocalAddress {
        text: format!("{address}, {town}"),
        country: "JP",
        postcode: None,
        parts: Some(japanese_parts(address)?),
    })
}

const KANJI_DIGITS: [&str; 20] = [
    "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二", "十三", "十四",
    "十五", "十六", "十七", "十八", "十九", "二十",
];

/// A Japanese address written the usual way, large to small in one piece
/// ("兵庫県西宮市里中町3丁目6番地5"), as the index wants it: the street and
/// number first, then the town, then the prefecture, apart
/// ("里中町三丁目6-5 西宮市 兵庫県"). `None` when the text is not of that
/// shape.
pub fn japanese_small_to_large(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    // Full-width digits and the dashes used between block and house number.
    let chars: Vec<char> = text.chars().map(japanese_char).collect();
    if !chars
        .first()
        .is_some_and(|ch| matches!(*ch as u32, 0x3040..=0x30FF | 0x4E00..=0x9FFF))
    {
        return None;
    }
    // "3丁目" is stored "三丁目".
    let mut head_and_tail: Vec<char> = Vec::with_capacity(chars.len());
    let mut at = 0;
    while at < chars.len() {
        let mut end = at;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        let chome = end > at && chars.get(end) == Some(&'丁') && chars.get(end + 1) == Some(&'目');
        if chome {
            let number: usize = chars[at..end].iter().collect::<String>().parse().ok()?;
            head_and_tail.extend(KANJI_DIGITS.get(number.checked_sub(1)?)?.chars());
            head_and_tail.extend(['丁', '目']);
            at = end + 2;
        } else if end > at {
            head_and_tail.extend(&chars[at..end]);
            at = end;
        } else {
            head_and_tail.push(chars[at]);
            at += 1;
        }
    }
    let chars = head_and_tail;
    // The number: the longest ending made of digits and the words written
    // between them ("6番地5", "6-5", "6番5号").
    let in_number = |ch: char| ch.is_ascii_digit() || matches!(ch, '-' | '番' | '地' | '号' | 'の');
    let mut cut = chars.len();
    while cut > 0 && in_number(chars[cut - 1]) {
        cut -= 1;
    }
    while cut < chars.len() && !chars[cut].is_ascii_digit() {
        cut += 1;
    }
    if cut == chars.len() || cut == 0 {
        return None;
    }
    let mut number = String::new();
    for ch in &chars[cut..] {
        if ch.is_ascii_digit() {
            number.push(*ch);
        } else if !number.ends_with('-') {
            number.push('-');
        }
    }
    let number = number.trim_end_matches('-');
    let head = &chars[..cut];
    // Prefecture: "東京都", "北海道", "京都府", "神奈川県".
    let prefecture = (2..=3usize)
        .find(|&at| {
            head.get(at)
                .is_some_and(|ch| matches!(ch, '都' | '道' | '府' | '県'))
        })
        .map(|at| at + 1)
        .unwrap_or(0);
    let rest = &head[prefecture..];
    let first =
        |wanted: &[char], from: usize| (from..rest.len()).find(|&at| wanted.contains(&rest[at]));
    let district = first(&['郡'], 1).filter(|&gun| first(&['市'], 1).is_none_or(|city| gun < city));
    let town = district
        .and_then(|gun| first(&['町', '村'], gun + 2))
        .or_else(|| {
            first(&['市'], 1).map(|mut city| {
                if rest.get(city + 1) == Some(&'市') {
                    city += 1;
                }
                // A ward of a large city: "相模原市南区", "さいたま市見沼区".
                (city + 2..(city + 6).min(rest.len()))
                    .find(|&at| rest[at] == '区')
                    .unwrap_or(city)
            })
        })
        .or_else(|| first(&['区'], 1))
        .map(|at| at + 1)
        .unwrap_or(0);
    if town == 0 && prefecture == 0 {
        return None;
    }
    let street: String = rest[town..].iter().collect();
    if street.is_empty() {
        return None;
    }
    let mut out = format!("{street}{number}");
    if town > 0 {
        out.push(' ');
        out.extend(&rest[..town]);
    }
    if prefecture > 0 {
        out.push(' ');
        out.extend(&head[..prefecture]);
    }
    Some(out)
}

/// What a short street-type or "saint" token of a query may stand for, as
/// the index has it (the index folds "straße" to "st" and "avenida" to
/// "ave"; the others it keeps in full).
fn long_forms(token: &str, first: bool, last: bool) -> &'static [&'static str] {
    match token {
        "str" => &["st", "straat"],
        "av" | "avda" => &["ave"],
        "bd" => &["blvd"],
        "ch" => &["chemin"],
        "rte" => &["route"],
        "imp" => &["impasse"],
        "all" => &["allee"],
        "pza" | "plz" => &["plaza"],
        "ctra" => &["carretera"],
        "pso" => &["paseo"],
        "cl" => &["calle"],
        "tv" => &["travessa"],
        "al" => &["alameda"],
        "rod" => &["rodovia"],
        "estr" => &["estrada"],
        "pzza" => &["piazza"],
        "priv" => &["privada"],
        "cda" => &["cerrada"],
        "sta" => &["santa"],
        "sto" => &["santo"],
        "ste" => &["sainte"],
        "c" if first && !last => &["calle"],
        "r" if first && !last => &["rua"],
        "v" if first && !last => &["via"],
        "s" if !last => &["san", "santa", "sao", "santo"],
        _ => &[],
    }
}

/// Italian short forms that the tokenizer splits in two: "P.zza", "C.so",
/// "V.le", "L.go".
fn long_form_of_pair(left: &str, right: &str) -> Option<&'static str> {
    Some(match (left, right) {
        ("p", "zza") => "piazza",
        ("c", "so") => "corso",
        ("v", "le") => "viale",
        ("l", "go") => "largo",
        _ => return None,
    })
}

const VARIANTS_MAX: usize = 5;

/// The same tokens with one short form written out. `saints_only`: for the
/// words of a place name, where only "S.", "Sta.", "Sto." and "Ste." occur.
pub fn long_form_variants(sequence: &[String], saints_only: bool) -> Vec<Vec<String>> {
    let mut variants: Vec<Vec<String>> = Vec::new();
    for at in 0..sequence.len() {
        let token = sequence[at].as_str();
        let (first, last) = (at == 0, at + 1 == sequence.len());
        let mut replace = |from: usize, to: usize, with: &str| {
            if variants.len() < VARIANTS_MAX {
                let mut variant = sequence[..from].to_vec();
                variant.push(with.to_string());
                variant.extend_from_slice(&sequence[to..]);
                variants.push(variant);
            }
        };
        if saints_only && !matches!(token, "s" | "sta" | "sto" | "ste") {
            continue;
        }
        for long in long_forms(token, first, last) {
            replace(at, at + 1, long);
        }
        if saints_only {
            continue;
        }
        if let Some(long) = sequence
            .get(at + 1)
            .and_then(|next| long_form_of_pair(token, next))
        {
            replace(at, at + 2, long);
        }
        // "Herderstr." is "Herderstraße", "Scherpakkerstr." "Scherpakkerstraat".
        if token.len() >= 6 && token.is_ascii() {
            if let Some(stem) = token.strip_suffix("str") {
                replace(at, at + 1, &format!("{stem}strasse"));
                replace(at, at + 1, &format!("{stem}straat"));
            }
        }
    }
    variants
}

/// Whether a token is what is written after a house number as part of it:
/// one letter, "bis", "ter", "quater", or Taiwan's 號 marker.
pub fn is_number_suffix(token: &str) -> bool {
    matches!(token, "bis" | "ter" | "quater" | "號")
        || (token.len() == 1 && token.chars().all(|ch| ch.is_ascii_alphabetic()))
}

/// The query tokenizer already folds digit width. Compare old and new TW
/// blocks in place, keeping the original number for display and reverse.
/// A bare number and one ending in 號 can identify different addresses.
pub(crate) fn taiwan_number_matches(stored: &str, query: &str) -> bool {
    stored.chars().map(fold_digit).eq(query.chars())
}

fn fold_digit(ch: char) -> char {
    match ch {
        '０'..='９' => char::from(b'0' + (ch as u32 - '０' as u32) as u8),
        _ => ch,
    }
}

/// The other ways one house number is written: "5b" for "5bis", "5bis" for
/// "5b", likewise "t" / "ter" and "q" / "quater".
pub fn number_forms(number: &str) -> Vec<String> {
    let digits = number.chars().take_while(char::is_ascii_digit).count();
    let (stem, suffix) = number.split_at(digits);
    let other = match suffix {
        "b" => "bis",
        "bis" => "b",
        "t" => "ter",
        "ter" => "t",
        "q" => "quater",
        "quater" => "q",
        _ => return Vec::new(),
    };
    if stem.is_empty() {
        return Vec::new();
    }
    vec![format!("{stem}{other}")]
}

/// "12b" as house number 12, unit "b": `(number, unit)`.
pub fn number_and_unit(number: &str) -> Option<(&str, &str)> {
    if number.ends_with('號') {
        return None;
    }
    let digits = number.chars().take_while(char::is_ascii_digit).count();
    (digits > 0 && digits < number.len()).then(|| number.split_at(digits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_requires_a_known_shape_and_explicit_country() {
        let local = local_address("KR 9B S 12A 3, Bogotá, co").unwrap();
        let parts = local.parts.unwrap();
        assert_eq!(
            (parts.street, parts.number.as_str(), local.country),
            ("KR 9B S", "12A 3", "CO")
        );
        for other in [
            "Main Street 12 34, Boulder, CO",
            "CL 7 12 34, Bogotá",
            "CL 7 12 34, Quito, EC",
            "CL 7 12 34 56, Bogotá, CO",
            "CL 7 12 34567, Bogotá, CO",
            "Hlavná 123, Mesto, SK",
            "Hlavná 12/34, Mesto, CZ",
            "Hlavná 12/34/56, Mesto, SK",
            "Hlavná 12/34, , SK",
            "Lesná 12/34AB, Mesto, Slovensko",
            "Main Street #1-2, Boulder, CO",
            "CL 77 #12-34-5, Bogotá, CO",
            "Park Road 12-14, Sydney, CA",
            "Pikk 12/34, Tallinn, LT",
            "Seestrasse 12.3.4, Bern, CH",
            "Kade 12--34, Delft, NL",
            "Saulės g. 5, Vilnius, LV",
        ] {
            assert!(local_address(other).is_none(), "{other}");
        }
    }

    #[test]
    fn regional_postcodes_require_a_country_and_a_town() {
        for text in [
            "10 Maple Street, K1A 0B1, Canada",
            "10 Maple Street, Ottawa K1A 0B",
            "10 Maple Street, Ottawa K1A 0B, CA",
            "10 Maple Street, Ottawa K1A 0B1, US",
            "10 Main Street, Los Angeles 90001, CA",
            "Rua Verde 10, 5000-0010 Recife, BR",
            "Rua Verde 10, 50000-010 Recife",
        ] {
            assert!(local_address(text).is_none(), "{text}");
        }
        let ca = local_address("10 Maple Street, Ottawa, k1a 0b1, Canada").unwrap();
        assert_eq!(ca.postcode.as_deref(), Some("K1A0B1"));
        assert_eq!(ca.text, "10 Maple Street, Ottawa, CA");
    }

    #[test]
    fn a_postcode_before_the_town_is_left_out() {
        assert_eq!(
            without_postcode("Klausdorfer Straße 87a, 24161 Altenholz", false).as_deref(),
            Some("Klausdorfer Straße 87a, Altenholz")
        );
        assert_eq!(
            without_postcode("26bis Rue Gambetta, 77230 Saint-Mard", false).as_deref(),
            Some("26bis Rue Gambetta, Saint-Mard")
        );
        assert_eq!(
            without_postcode("Plein de Mate 20, 4564 CG Sint Jansteen", false).as_deref(),
            Some("Plein de Mate 20, Sint Jansteen")
        );
        assert_eq!(without_postcode("15 Rue du 8 Mai 1945 Paris", false), None);
        assert_eq!(without_postcode("Calle 5 Colón Madrid", false), None);
        assert_eq!(without_postcode("12 Rúa Mayor, Colón", false), None);
        assert_eq!(
            without_postcode("Rua 15 de Novembro 1500 Ilhéus", false),
            None
        );
        assert_eq!(
            without_postcode("Calle Bilbao Pp3/Pib 1522, Ponferrada", false),
            None
        );
        assert_eq!(
            without_postcode("661 Willet Road Hamburg NY 14075", false),
            None
        );
        assert_eq!(without_postcode("12345 Main St Springfield", false), None);
        // An index with postcodes keeps the one that ends the query.
        assert_eq!(
            without_postcode("Keizersgracht 109 1015 CJ", false).as_deref(),
            Some("Keizersgracht 109 CJ")
        );
        assert_eq!(without_postcode("Keizersgracht 109 1015 CJ", true), None);
        assert_eq!(
            without_postcode("Plein de Mate 20, 4564 CG Sint Jansteen", true).as_deref(),
            Some("Plein de Mate 20, Sint Jansteen")
        );
    }

    #[test]
    fn a_japanese_address_is_turned_small_to_large() {
        assert_eq!(
            japanese_small_to_large("兵庫県西宮市里中町3丁目6-5").as_deref(),
            Some("里中町三丁目6-5 西宮市 兵庫県")
        );
        assert_eq!(
            japanese_small_to_large("東京都板橋区加賀二丁目7番地9").as_deref(),
            Some("加賀二丁目7-9 板橋区 東京都")
        );
        assert_eq!(
            japanese_small_to_large("埼玉県さいたま市見沼区染谷一丁目５－９").as_deref(),
            Some("染谷一丁目5-9 さいたま市見沼区 埼玉県")
        );
        assert_eq!(
            japanese_small_to_large("千葉県市川市八幡四丁目7-9").as_deref(),
            Some("八幡四丁目7-9 市川市 千葉県")
        );
        assert_eq!(
            japanese_small_to_large("伊丹市伊丹四丁目9-5").as_deref(),
            Some("伊丹四丁目9-5 伊丹市")
        );
        assert_eq!(
            japanese_small_to_large("北海道岩内郡岩内町字万代9-11").as_deref(),
            Some("字万代9-11 岩内郡岩内町 北海道")
        );
        assert_eq!(japanese_small_to_large("東京タワー"), None);
        assert_eq!(japanese_small_to_large("新宿区"), None);
    }

    #[test]
    fn short_street_types_are_written_out() {
        let tokens = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert!(long_form_variants(&tokens("herderstr"), false).contains(&tokens("herderstrasse")));
        assert!(long_form_variants(&tokens("c doctor fleming"), false)
            .contains(&tokens("calle doctor fleming")));
        assert!(long_form_variants(&tokens("p zza garibaldi"), false)
            .contains(&tokens("piazza garibaldi")));
        assert!(long_form_variants(&tokens("s dona di piave"), true)
            .contains(&tokens("san dona di piave")));
        assert!(long_form_variants(&tokens("main st"), false).is_empty());
    }

    /// A panic here would be a failed request in the Worker: every prefix
    /// and every word order of some awkward queries goes through.
    #[test]
    fn no_text_makes_it_panic() {
        let samples = [
            "12 Rúa Mayor, 15001 Coruña",
            "Plein 20, 4564 CG Sint Jansteen",
            "Straße 1, 0123é München",
            "兵庫県西宮市里中町3丁目6番地5号",
            "東京都千代田区1-1",
            "市市市市1",
            "郡町村区市県1-2-3",
            "１２３４５６",
            "3丁目",
            "99丁目9",
            "กรุงเทพ 10110 ถนน",
            "é 1234 é",
            "1234 AB",
            "a, 12345 b",
            "🙂 12345 🙂 6",
        ];
        for sample in samples {
            let chars: Vec<char> = sample.chars().collect();
            for end in 0..=chars.len() {
                for start in 0..=end {
                    let text: String = chars[start..end].iter().collect();
                    let _ = local_address(&text);
                    let _ = without_postcode(&text, false);
                    let _ = japanese_small_to_large(&text);
                    let tokens: Vec<String> = crate::text::tokenize_query(&text);
                    let _ = long_form_variants(&tokens, false);
                    let _ = long_form_variants(&tokens, true);
                    for token in &tokens {
                        let _ = number_forms(token);
                        let _ = number_and_unit(token);
                        let _ = is_number_suffix(token);
                    }
                }
            }
        }
    }

    #[test]
    fn house_numbers_meet_their_other_forms() {
        assert_eq!(number_forms("5b"), vec!["5bis"]);
        assert_eq!(number_forms("8bis"), vec!["8b"]);
        assert!(number_forms("12").is_empty());
        assert_eq!(number_and_unit("12b"), Some(("12", "b")));
        assert_eq!(number_and_unit("12"), None);
    }
}
