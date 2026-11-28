//! Typographic comparison and cleanup of provider values.
//!
//! Provider metadata is plain text, often with markup and entities. BibTeX values
//! are hand-curated LaTeX. These helpers decide when both spell the same value,
//! and turn a provider value that really is new into safe LaTeX.

use std::sync::OnceLock;

use icu_normalizer::DecomposingNormalizerBorrowed;
use regex::{Captures, Regex};
use scraper::Html;

/// Fields typeset by LaTeX. Identifiers and links such as `doi` and `url` are verbatim.
const TEXT_FIELDS: &[&str] = &[
    "title",
    "author",
    "editor",
    "journal",
    "booktitle",
    "publisher",
    "volume",
    "number",
    "pages",
    "eid",
];

/// Whether two field values differ at most typographically: grouping braces, TeX
/// accents versus Unicode letters, markup, entities, letter case, spacing, straight
/// versus curly quotes, TeX dash and quote ligatures, page-range dashes, or a trailing
/// title asterisk or period.
pub fn equivalent(field: &str, current: &str, provider: &str) -> bool {
    if current == provider {
        return true;
    }
    if !TEXT_FIELDS.contains(&field) && field != "doi" {
        return false;
    }
    comparison_key(field, current).is_some_and(|key| comparison_key(field, provider) == Some(key))
}

/// Convert a provider value into the form written to BibTeX when it is new or changed.
pub fn sanitize(field: &str, value: &str) -> String {
    if !TEXT_FIELDS.contains(&field) {
        return value.to_owned();
    }
    let plain = plain_text(value);
    escape_latex(&plain.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Whether a preserving replacement may write `entry` where the provider said `provider`.
pub(crate) fn accepts(field: &str, entry: &str, provider: &str) -> bool {
    equivalent(field, entry, provider) || entry == sanitize(field, provider)
}

/// Remove known HTML, JATS and MathML tags, then decode character references.
pub(crate) fn plain_text(value: &str) -> String {
    static MARKUP: OnceLock<Regex> = OnceLock::new();
    static ENTITY: OnceLock<Regex> = OnceLock::new();
    let markup = MARKUP.get_or_init(|| {
        Regex::new(concat!(
            r"<!\[CDATA\[|\]\]>|<!--(?s:.*?)-->|",
            r"</?(?:(?:mml|jats):[A-Za-z][A-Za-z0-9-]*|(?i:",
            "a|abbr|b|bold|br|em|ext-link|font|i|inf|inline-formula|italic|math|mfrac|mi|mn|mo|",
            "monospace|mover|mrow|msqrt|mstyle|msub|msubsup|msup|mtext|munder|named-content|",
            "ovl|p|roman|sans-serif|sc|scp|semantics|small|span|strike|strong|styled-content|",
            "sub|sup|tex-math|title|tt|u|underline|uri|xref))",
            r#"(?:\s+[A-Za-z_:][-A-Za-z0-9_:.]*\s*=\s*(?:"[^"]*"|'[^']*'))*\s*/?>"#,
        ))
        .expect("markup regex is a compile-time constant")
    });
    let entity = ENTITY.get_or_init(|| {
        Regex::new(r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z][A-Za-z0-9]*);")
            .expect("entity regex is a compile-time constant")
    });
    // Decode first so that entity-encoded markup is removed as well.
    let decoded = entity.replace_all(value, |reference: &Captures<'_>| {
        Html::parse_fragment(&reference[0])
            .root_element()
            .text()
            .collect::<String>()
    });
    markup.replace_all(&decoded, "").into_owned()
}

/// Escape `& % # _ $`, leaving existing TeX commands and `$...$` math untouched.
fn escape_latex(value: &str) -> String {
    let characters: Vec<char> = value.chars().collect();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if character == '\\' {
            output.extend(characters[index..].iter().take(2));
            index += 2;
            continue;
        }
        if character == '$'
            && let Some(end) = math_end(&characters, index)
        {
            output.extend(&characters[index..end]);
            index = end;
            continue;
        }
        if matches!(character, '&' | '%' | '#' | '_' | '$') {
            output.push('\\');
        }
        output.push(character);
        index += 1;
    }
    output
}

/// The position after a math span opening at `start`. As in Pandoc, the delimiters
/// must hug their content and a closing dollar cannot precede a digit, so that
/// currency amounts are not mistaken for math.
fn math_end(characters: &[char], start: usize) -> Option<usize> {
    let width = if characters.get(start + 1) == Some(&'$') {
        2
    } else {
        1
    };
    let body = start + width;
    if characters.get(body).is_none_or(|next| next.is_whitespace()) {
        return None;
    }
    let mut index = body;
    while index < characters.len() {
        match characters[index] {
            '\\' => index += 2,
            '$' => {
                let end = index + width;
                let closes = index > body
                    && !characters[index - 1].is_whitespace()
                    && (width == 1 || characters.get(index + 1) == Some(&'$'))
                    && !characters.get(end).is_some_and(char::is_ascii_digit);
                return closes.then_some(end);
            }
            _ => index += 1,
        }
    }
    None
}

fn comparison_key(field: &str, value: &str) -> Option<String> {
    if !braces_balanced(value) {
        return None;
    }
    let text = plain_punctuation(&tex_to_unicode(&plain_text(value)));
    let text = lowercase_text(&DecomposingNormalizerBorrowed::new_nfd().normalize(&text));
    let mut key = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if field == "title" {
        let length = key
            .trim_end_matches(['*', '\u{2217}', '\u{204e}', '.', ' '])
            .len();
        key.truncate(length);
    }
    if matches!(field, "pages" | "number") {
        key = key
            .split(|character| matches!(character, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}'))
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
    }
    Some(key)
}

/// Spell TeX ligatures as the characters they print, and curly quotes as straight ones.
fn plain_punctuation(value: &str) -> String {
    value
        .replace("---", "\u{2014}")
        .replace("--", "\u{2013}")
        .replace("``", "\"")
        .replace("''", "\"")
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'")
}

/// Lowercase everything but TeX command names: `\Delta` and `\delta` differ.
fn lowercase_text(value: &str) -> String {
    let mut command = false;
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        if command && character.is_ascii_alphabetic() {
            output.push(character);
        } else {
            command = character == '\\';
            output.extend(character.to_lowercase());
        }
    }
    output
}

fn braces_balanced(value: &str) -> bool {
    let mut depth = 0usize;
    let mut escaped = false;
    for character in value.chars() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' if depth == 0 => return false,
            '}' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

/// Reduce the TeX found in bibliography values to the text it prints. Unknown
/// commands are kept, so values using them only match themselves.
fn tex_to_unicode(value: &str) -> String {
    let characters: Vec<char> = value.chars().collect();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        index += 1;
        match character {
            '{' | '}' => {}
            '~' => output.push(' '),
            '\\' => index = tex_command(&characters, index, &mut output),
            other => output.push(other),
        }
    }
    output
}

/// Handle the command following a backslash and return the next unread position.
fn tex_command(characters: &[char], start: usize, output: &mut String) -> usize {
    let Some(&first) = characters.get(start) else {
        output.push('\\');
        return start;
    };
    if !first.is_ascii_alphabetic() {
        let mark = match first {
            '"' => '\u{308}',
            '\'' => '\u{301}',
            '`' => '\u{300}',
            '^' => '\u{302}',
            '~' => '\u{303}',
            '=' => '\u{304}',
            '.' => '\u{307}',
            '&' | '%' | '#' | '_' | '$' | '{' | '}' | ' ' => {
                output.push(first);
                return start + 1;
            }
            _ => {
                output.push('\\');
                output.push(first);
                return start + 1;
            }
        };
        return accent(characters, start + 1, mark, output).unwrap_or_else(|| {
            output.push('\\');
            output.push(first);
            start + 1
        });
    }
    let mut end = start;
    while characters.get(end).is_some_and(char::is_ascii_alphabetic) {
        end += 1;
    }
    let name: String = characters[start..end].iter().collect();
    let mark = match name.as_str() {
        "u" => Some('\u{306}'),
        "v" => Some('\u{30c}'),
        "H" => Some('\u{30b}'),
        "c" => Some('\u{327}'),
        "d" => Some('\u{323}'),
        "b" => Some('\u{331}'),
        "k" => Some('\u{328}'),
        "r" => Some('\u{30a}'),
        _ => None,
    };
    if let Some(next) = mark.and_then(|mark| accent(characters, end, mark, output)) {
        return next;
    }
    let letter = match name.as_str() {
        "ss" => "ß",
        "o" => "ø",
        "O" => "Ø",
        "l" => "ł",
        "L" => "Ł",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "aa" => "å",
        "AA" => "Å",
        "i" => "ı",
        "j" => "ȷ",
        // Font commands are markup: only their argument is printed.
        "emph" | "textit" | "textbf" | "textsc" | "texttt" | "textrm" | "textsf"
        | "textsuperscript" | "textsubscript" | "em" | "it" | "bf" | "sc" | "tt" | "rm" => "",
        _ => {
            output.push('\\');
            output.push_str(&name);
            return end;
        }
    };
    output.push_str(letter);
    // TeX ignores the spaces that terminate a control word.
    while characters.get(end).is_some_and(|next| next.is_whitespace()) {
        end += 1;
    }
    end
}

/// Read an accent argument (`a`, `{a}`, `\i` or `{\i}`) and append the accented letter.
fn accent(characters: &[char], start: usize, mark: char, output: &mut String) -> Option<usize> {
    let skip_space = |mut index: usize| {
        while characters
            .get(index)
            .is_some_and(|next| next.is_whitespace())
        {
            index += 1;
        }
        index
    };
    let mut index = skip_space(start);
    let braced = characters.get(index) == Some(&'{');
    if braced {
        index = skip_space(index + 1);
    }
    let letter = match characters.get(index)? {
        '\\' => {
            let dotless = *characters.get(index + 1)?;
            if !matches!(dotless, 'i' | 'j')
                || characters
                    .get(index + 2)
                    .is_some_and(char::is_ascii_alphabetic)
            {
                return None;
            }
            index += 2;
            dotless
        }
        &letter if letter.is_alphabetic() => {
            index += 1;
            letter
        }
        _ => return None,
    };
    if braced {
        index = skip_space(index);
        if characters.get(index) != Some(&'}') {
            return None;
        }
        index += 1;
    }
    output.push(letter);
    output.push(mark);
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typographic_variants_are_equivalent() {
        for (field, current, provider) in [
            ("title", "{A Study of Things}", "A Study of Things"),
            ("title", "A study of {DNA}", "A Study of DNA"),
            ("title", "A Study of Things", "A Study of Things*"),
            ("title", "A Study of Things", "A Study of Things \u{2217}"),
            (
                "title",
                "Growth of \\emph{E. coli}",
                "Growth of <i>E. coli</i>",
            ),
            ("title", "{\\it Ab initio} methods", "Ab initio methods"),
            (
                "title",
                "Salt \\& light: 5\\% more",
                "Salt &amp; light: 5% more",
            ),
            ("title", "Two\n   lines", "Two lines"),
            ("author", "K{\\\"a}stner, Zo\\\"{e}", "Kästner, Zoë"),
            ("author", "{\\\"{O}}zg{\\\"u}r, Ay\\c{s}e", "Özgür, Ayşe"),
            (
                "author",
                "Dvo{\\v r}{\\'a}k, Anton\\'{\\i}n",
                "Dvořák, Antonín",
            ),
            (
                "author",
                "S{\\o}rensen, {\\L}ukasz and Wei{\\ss}, Max",
                "Sørensen, Łukasz and Weiß, Max",
            ),
            ("author", "Garc\\'ia, Jos\\'e", "Garci\u{301}a, José"),
            ("title", "Newton's rule", "Newton\u{2019}s rule"),
            (
                "title",
                "The ``best'' case",
                "The \u{201c}best\u{201d} case",
            ),
            (
                "title",
                "Protein--protein contact",
                "Protein\u{2013}protein contact",
            ),
            ("title", "Heat---and work", "Heat\u{2014}and work"),
            ("title", "A Study of Things", "A Study of Things."),
            ("pages", "147--169", "147-169"),
            ("pages", "147 -- 169", "147\u{2013}169"),
            ("number", "3--4", "3-4"),
            ("journal", "Journal of Examples", "JOURNAL OF EXAMPLES"),
            ("doi", "10.1234/AB\\_c", "10.1234/ab_c"),
        ] {
            assert!(
                equivalent(field, current, provider),
                "{field}: {current:?} / {provider:?}"
            );
        }
    }

    #[test]
    fn substantive_differences_are_not_equivalent() {
        for (field, current, provider) in [
            ("title", "A Study of Things", "A Study of Thing"),
            ("title", "Kastner states", "Kästner states"),
            ("title", "The $\\alpha$ phase", "The $\\beta$ phase"),
            ("title", "The $\\Delta$ phase", "The $\\delta$ phase"),
            ("title", "Costs of 5\\%", "Costs of 5"),
            ("title", "Unbalanced title", "Unbalanced } title"),
            (
                "title",
                "Protein-protein contact",
                "Protein\u{2013}protein contact",
            ),
            ("title", "Heat--and work", "Heat\u{2014}and work"),
            ("journal", "J. Ex.", "J. Ex"),
            ("author", "Doe, Jane", "Doe, J."),
            ("pages", "147--169", "147-170"),
            ("pages", "147", "147-169"),
            ("volume", "12", "13"),
            ("url", "https://example.com/A", "https://example.com/a"),
            ("year", "2025", "2026"),
        ] {
            assert!(
                !equivalent(field, current, provider),
                "{field}: {current:?} / {provider:?}"
            );
        }
    }

    #[test]
    fn new_values_lose_markup_and_gain_latex_escapes() {
        for (value, expected) in [
            ("<i>WORD</i> &amp; more", "WORD \\& more"),
            (
                "R&D at 100% in C# with a_b",
                "R\\&D at 100\\% in C\\# with a\\_b",
            ),
            ("&lt;i&gt;WORD&lt;/i&gt;", "WORD"),
            ("Caf&eacute;&nbsp;caf&#233; &#x2013; x", "Café café – x"),
            ("H<sub>2</sub>O\n    <scp>DNA</scp>", "H2O DNA"),
            (
                "<mml:math xmlns:mml=\"x\"><mml:mi>H</mml:mi></mml:math> gas",
                "H gas",
            ),
            ("Already \\& escaped \\_", "Already \\& escaped \\_"),
            ("Decay of $H_2$ and $n$-body", "Decay of $H_2$ and $n$-body"),
            ("From $5 to $10", "From \\$5 to \\$10"),
            ("$5-$10 and $", "\\$5-\\$10 and \\$"),
            ("If a < b and c > d", "If a < b and c > d"),
            ("Type List<T> &unknown;", "Type List<T> \\&unknown;"),
        ] {
            assert_eq!(sanitize("title", value), expected, "{value:?}");
        }
    }

    #[test]
    fn identifiers_and_links_are_never_rewritten() {
        let url = "https://example.com/a_b?x=1&y=%20#part";
        assert_eq!(sanitize("url", url), url);
        assert_eq!(sanitize("doi", "10.1234/a_b"), "10.1234/a_b");
    }
}
