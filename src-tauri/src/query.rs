use crate::error::AppError;
use serde::{Deserialize, Serialize};

// Selalu ditempel: email berbintang & "Penting" nggak pernah kena.
pub const PROTECT: &str = "-is:starred -is:important";

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Filters {
    #[serde(rename = "older-than")]
    pub older_than: Option<String>,
    pub before: Option<String>,
    pub category: Option<String>,
    pub from: Option<String>,
    pub query: Option<String>,
}

const CATEGORIES: &[&str] = &["promotions", "social", "updates", "forums", "primary"];

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn any_of(key: &str, values: &[String]) -> String {
    let parts: Vec<String> = values.iter().map(|v| format!("{key}:{v}")).collect();
    if parts.len() == 1 {
        parts[0].clone()
    } else {
        format!("({})", parts.join(" OR "))
    }
}

fn is_valid_older_than(v: &str) -> bool {
    let Some(unit) = v.chars().last() else {
        return false;
    };
    if !matches!(unit, 'd' | 'm' | 'y') {
        return false;
    }
    let digits = &v[..v.len() - unit.len_utf8()];
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_before(v: &str) -> bool {
    let parts: Vec<&str> = v.split(|c| c == '-' || c == '/').collect();
    parts.len() == 3
        && parts[0].len() == 4
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && (1..=2).contains(&parts[1].len())
        && parts[1].bytes().all(|b| b.is_ascii_digit())
        && (1..=2).contains(&parts[2].len())
        && parts[2].bytes().all(|b| b.is_ascii_digit())
}

fn trimmed_non_empty(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

pub fn build_query(opts: &Filters) -> Result<String, AppError> {
    let mut parts: Vec<String> = Vec::new();

    if let Some(v) = trimmed_non_empty(&opts.older_than) {
        if !is_valid_older_than(v) {
            return Err(AppError::bad_request(format!(
                "--older-than harus kayak 3y, 6m, atau 90d (dapat: \"{v}\")"
            )));
        }
        parts.push(format!("older_than:{v}"));
    }

    if let Some(v) = trimmed_non_empty(&opts.before) {
        if !is_valid_before(v) {
            return Err(AppError::bad_request(format!(
                "--before harus format 2022-01-01 (dapat: \"{v}\")"
            )));
        }
        parts.push(format!("before:{}", v.replace('-', "/")));
    }

    if let Some(v) = trimmed_non_empty(&opts.category) {
        let cats: Vec<String> = split_csv(v).into_iter().map(|c| c.to_lowercase()).collect();
        let bad: Vec<&str> = cats
            .iter()
            .filter(|c| !CATEGORIES.contains(&c.as_str()))
            .map(String::as_str)
            .collect();
        if !bad.is_empty() {
            return Err(AppError::bad_request(format!(
                "Kategori nggak dikenal: {}. Pilihan: {}",
                bad.join(", "),
                CATEGORIES.join(", ")
            )));
        }
        if !cats.is_empty() {
            parts.push(any_of("category", &cats));
        }
    }

    if let Some(v) = trimmed_non_empty(&opts.from) {
        let senders = split_csv(v);
        if !senders.is_empty() {
            parts.push(any_of("from", &senders));
        }
    }

    if let Some(v) = trimmed_non_empty(&opts.query) {
        parts.push(format!("({v})"));
    }

    // Tanpa filter = semua email. Tolak, biar nggak kebablasan.
    if parts.is_empty() {
        return Err(AppError::bad_request(
            "Kasih minimal satu filter: --older-than, --before, --category, --from, atau --query",
        ));
    }

    Ok(format!("{} {PROTECT}", parts.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_all_filters_and_always_protects_starred_and_important() {
        let q = build_query(&Filters {
            older_than: Some("3y".into()),
            before: Some("2022-01-01".into()),
            category: Some("promotions,social".into()),
            from: Some("a@x.com, toko.com".into()),
            query: Some("has:attachment".into()),
        })
        .unwrap();
        assert_eq!(
            q,
            format!(
                "older_than:3y before:2022/01/01 (category:promotions OR category:social) (from:a@x.com OR from:toko.com) (has:attachment) {PROTECT}"
            )
        );
    }

    #[test]
    fn single_value_has_no_parentheses_and_lowercases_category() {
        let q = build_query(&Filters {
            category: Some("Promotions".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(q, format!("category:promotions {PROTECT}"));
    }

    #[test]
    fn protection_always_appended_even_with_free_query() {
        let q = build_query(&Filters {
            query: Some("is:starred".into()),
            ..Default::default()
        })
        .unwrap();
        assert!(q.ends_with("-is:starred -is:important"));
    }

    #[test]
    fn rejects_empty_or_whitespace_filters() {
        assert!(build_query(&Filters::default())
            .unwrap_err()
            .error
            .contains("minimal satu filter"));
        assert!(build_query(&Filters {
            from: Some(" , ".into()),
            ..Default::default()
        })
        .unwrap_err()
        .error
        .contains("minimal satu filter"));
    }

    #[test]
    fn rejects_invalid_filter_formats() {
        assert!(build_query(&Filters {
            older_than: Some("3 tahun".into()),
            ..Default::default()
        })
        .unwrap_err()
        .error
        .contains("older-than"));
        assert!(build_query(&Filters {
            before: Some("01-01-2022".into()),
            ..Default::default()
        })
        .unwrap_err()
        .error
        .contains("before"));
        assert!(build_query(&Filters {
            category: Some("spam".into()),
            ..Default::default()
        })
        .unwrap_err()
        .error
        .contains("Kategori"));
    }
}
