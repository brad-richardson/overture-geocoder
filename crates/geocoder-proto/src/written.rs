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

/// A bounded extra reading for numbered streets in Colombia and dual house
/// numbers in Slovakia. Require the explicit country and comma boundaries
/// so two numbers in an arbitrary street name never get glued together.
pub(crate) struct Multipart<'a> {
    pub street: &'a str,
    pub number: &'a str,
    pub locality: &'a str,
    pub country: &'static str,
}

pub(crate) fn multipart(text: &str) -> Option<Multipart<'_>> {
    let (address, locality) = text.split_once(',')?;
    let (town, country) = locality.rsplit_once(',')?;
    if town.trim().is_empty() {
        return None;
    }
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit());
    let numbered = |part: &str| {
        let stem = part
            .strip_suffix(|c: char| c.is_ascii_alphabetic())
            .unwrap_or(part);
        digits(stem) && stem.len() <= 3
    };
    let address = address.trim();
    let (before, last) = address.rsplit_once(char::is_whitespace)?;
    let (country, street, number) = if country.trim().eq_ignore_ascii_case("SK") {
        let (first, second) = last.split_once('/')?;
        if !digits(first) || first.len() > 6 || !digits(second) || second.len() > 5 {
            return None;
        }
        ("SK", before.trim_end(), last)
    } else if country.trim().eq_ignore_ascii_case("CO") {
        let (street, first) = before.trim_end().rsplit_once(char::is_whitespace)?;
        let mut tokens = street.split_whitespace();
        let kind = tokens.next()?.to_ascii_uppercase();
        if !matches!(kind.as_str(), "CL" | "KR" | "DG" | "AV" | "TV")
            || !numbered(tokens.next()?)
            || tokens
                .next()
                .is_some_and(|d| !matches!(d.to_ascii_uppercase().as_str(), "S" | "N" | "E" | "O"))
            || tokens.next().is_some()
            || !numbered(first)
            || !digits(last)
            || last.len() > 3
        {
            return None;
        }
        (
            "CO",
            street.trim_end(),
            address[street.len()..].trim_start(),
        )
    } else {
        return None;
    };
    Some(Multipart {
        street,
        number,
        locality,
        country,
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
    let mut plain = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '－' | 'ー' | '‐' | '−' | '―' | '—' | '–' => plain.push('-'),
            other => plain.push(fold_digit(other)),
        }
    }
    let chars: Vec<char> = plain.chars().collect();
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
        let parts = multipart("KR 9B S 12A 3, Bogotá, co").unwrap();
        assert_eq!(
            (parts.street, parts.number, parts.country),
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
        ] {
            assert!(multipart(other).is_none(), "{other}");
        }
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
