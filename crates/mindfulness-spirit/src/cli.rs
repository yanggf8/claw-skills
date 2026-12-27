//! Argument parsing.
//!
//! `--account` and `--deliver-to` are deliberately absent: where an
//! installment goes is the column's `delivery_target`, and a second routing
//! source of truth is a way for the two to disagree.

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `draft_only` runs every pass and stops before anything is stored.
    Write { dry_run: bool, draft_only: bool },
    FixSignature { devto_id: i64, dry_run: bool },
    /// Fact-check a finished article against a saved source directory.
    Check { article: String, sources: String },
}

pub const USAGE: &str = "\
usage: mindfulness-spirit [write] [--dry-run | --draft-only]
       mindfulness-spirit fix-signature <DEVTO_ID> [--dry-run]
       mindfulness-spirit check <ARTICLE.md> <SOURCES_DIR>";

pub fn parse_args(argv: &[String]) -> Result<Command, String> {
    if argv.first().map(String::as_str) == Some("check") {
        return match &argv[1..] {
            [article, sources] if !article.starts_with('-') && !sources.starts_with('-') => {
                Ok(Command::Check {
                    article: article.clone(),
                    sources: sources.clone(),
                })
            }
            _ => Err("check requires an article file and a sources directory".into()),
        };
    }

    let (rest, fixing) = match argv.first().map(String::as_str) {
        Some("fix-signature") => (&argv[1..], true),
        Some("write") => (&argv[1..], false),
        _ => (argv, false),
    };

    let mut dry_run = false;
    let mut draft_only = false;
    let mut positional: Vec<&String> = Vec::new();
    for arg in rest {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--draft-only" if !fixing => draft_only = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown argument: {other}"))
            }
            _ => positional.push(arg),
        }
    }

    if !fixing {
        if let Some(extra) = positional.first() {
            return Err(format!("unexpected argument: {extra}"));
        }
        if dry_run && draft_only {
            return Err("--dry-run and --draft-only exclude each other".into());
        }
        return Ok(Command::Write {
            dry_run,
            draft_only,
        });
    }

    let id = positional
        .first()
        .ok_or("fix-signature requires a dev.to article id")?;
    let devto_id: i64 = id
        .parse()
        .map_err(|_| format!("dev.to article id must be a number, got {id}"))?;
    if positional.len() > 1 {
        return Err(format!("unexpected argument: {}", positional[1]));
    }
    Ok(Command::FixSignature { devto_id, dry_run })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn no_arguments_means_write() {
        assert_eq!(
            parse_args(&argv(&[])).unwrap(),
            Command::Write {
                dry_run: false,
                draft_only: false
            }
        );
    }

    #[test]
    fn the_write_subcommand_is_optional() {
        assert_eq!(
            parse_args(&argv(&["write", "--dry-run"])).unwrap(),
            parse_args(&argv(&["--dry-run"])).unwrap()
        );
    }

    #[test]
    fn fix_signature_needs_a_numeric_id() {
        assert_eq!(
            parse_args(&argv(&["fix-signature", "12345"])).unwrap(),
            Command::FixSignature {
                devto_id: 12345,
                dry_run: false
            }
        );
        assert!(parse_args(&argv(&["fix-signature"])).is_err());
        assert!(parse_args(&argv(&["fix-signature", "abc"])).is_err());
    }

    #[test]
    fn an_unknown_flag_is_rejected_rather_than_ignored() {
        // The install probe requires exit 2 on one of these; more to the point,
        // a silently-ignored flag lets a typo publish when the operator asked
        // for a dry run.
        assert!(parse_args(&argv(&["--dryrun"])).is_err());
        assert!(parse_args(&argv(&["--deliver-to", "123"])).is_err());
    }

    #[test]
    fn draft_only_belongs_to_write_alone() {
        assert_eq!(
            parse_args(&argv(&["--draft-only"])).unwrap(),
            Command::Write {
                dry_run: false,
                draft_only: true
            }
        );
        assert!(parse_args(&argv(&["--draft-only", "--dry-run"])).is_err());
        assert!(parse_args(&argv(&["fix-signature", "1", "--draft-only"])).is_err());
    }

    #[test]
    fn check_needs_exactly_an_article_and_a_directory() {
        assert_eq!(
            parse_args(&argv(&["check", "a.md", "d"])).unwrap(),
            Command::Check {
                article: "a.md".into(),
                sources: "d".into()
            }
        );
        assert!(parse_args(&argv(&["check", "a.md"])).is_err());
        assert!(parse_args(&argv(&["check", "--bogus", "d"])).is_err());
    }

    #[test]
    fn a_stray_positional_is_rejected() {
        assert!(parse_args(&argv(&["write", "extra"])).is_err());
        assert!(parse_args(&argv(&["fix-signature", "1", "2"])).is_err());
    }
}
