use std::path::PathBuf;

use anyhow::{bail, Result};
use chrono::{Datelike, NaiveDateTime};

use crate::model::MediaKind;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Literal(String),
    Year,
    YearShort,
    Month,
    MonthName,
    Day,
    Type,
}

/// A parsed destination-directory template like `{year}/{month}`.
/// `/` separates path components; everything else inside a component is
/// either a literal or one of the known `{token}`s.
#[derive(Debug, Clone)]
pub struct PathTemplate {
    // One Vec<Token> per path component.
    components: Vec<Vec<Token>>,
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

impl PathTemplate {
    pub fn parse(input: &str) -> Result<Self> {
        if input.is_empty() {
            bail!("template must not be empty");
        }
        let mut components = Vec::new();
        for comp in input.split('/') {
            if comp.is_empty() {
                bail!("template has an empty path component: {input:?}");
            }
            components.push(parse_component(comp)?);
        }
        Ok(PathTemplate { components })
    }

    pub fn render(&self, date: NaiveDateTime, kind: MediaKind) -> PathBuf {
        let mut path = PathBuf::new();
        for comp in &self.components {
            let mut s = String::new();
            for token in comp {
                match token {
                    Token::Literal(lit) => s.push_str(lit),
                    Token::Year => s.push_str(&format!("{:04}", date.year())),
                    Token::YearShort => s.push_str(&format!("{:02}", date.year() % 100)),
                    Token::Month => s.push_str(&format!("{:02}", date.month())),
                    Token::MonthName => s.push_str(MONTH_NAMES[date.month0() as usize]),
                    Token::Day => s.push_str(&format!("{:02}", date.day())),
                    Token::Type => s.push_str(kind.type_dir()),
                }
            }
            path.push(s);
        }
        path
    }
}

fn parse_component(comp: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = comp;
    while !rest.is_empty() {
        match rest.find('{') {
            None => {
                tokens.push(Token::Literal(rest.to_string()));
                break;
            }
            Some(start) => {
                if start > 0 {
                    tokens.push(Token::Literal(rest[..start].to_string()));
                }
                let Some(end) = rest[start..].find('}') else {
                    bail!("unclosed '{{' in template component {comp:?}");
                };
                let name = &rest[start + 1..start + end];
                tokens.push(match name {
                    "year" => Token::Year,
                    "year_short" => Token::YearShort,
                    "month" => Token::Month,
                    "month_name" => Token::MonthName,
                    "day" => Token::Day,
                    "type" => Token::Type,
                    other => bail!(
                        "unknown template token {{{other}}}; known tokens: \
                         {{year}} {{year_short}} {{month}} {{month_name}} {{day}} {{type}}"
                    ),
                });
                rest = &rest[start + end + 1..];
            }
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn date() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2023, 4, 7)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap()
    }

    #[test]
    fn default_template() {
        let t = PathTemplate::parse("{year}/{month}").unwrap();
        assert_eq!(t.render(date(), MediaKind::Photo), PathBuf::from("2023/04"));
    }

    #[test]
    fn mixed_literals_and_tokens() {
        let t = PathTemplate::parse("{year}/{year}-{month}-{day}").unwrap();
        assert_eq!(
            t.render(date(), MediaKind::Photo),
            PathBuf::from("2023/2023-04-07")
        );
    }

    #[test]
    fn type_and_names() {
        let t = PathTemplate::parse("{type}/{year}/{month_name}").unwrap();
        assert_eq!(
            t.render(date(), MediaKind::Video),
            PathBuf::from("Videos/2023/April")
        );
        let t = PathTemplate::parse("{year_short}").unwrap();
        assert_eq!(t.render(date(), MediaKind::Photo), PathBuf::from("23"));
    }

    #[test]
    fn errors() {
        assert!(PathTemplate::parse("").is_err());
        assert!(PathTemplate::parse("{nope}").is_err());
        assert!(PathTemplate::parse("{year").is_err());
        assert!(PathTemplate::parse("{year}//{month}").is_err());
    }
}
