//! Format rules (refusals) and size budgets (warnings) of memory files (§6.1, §6.5).

use rexomp_domain::wrap::WrapResult;

use crate::tree::Kind;

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct Report {
    /// The write is refused.
    pub errors: Vec<String>,
    /// The write goes through, exit 0; the file should be compacted.
    pub warnings: Vec<String>,
}

pub struct Format;

impl Format {
    pub const MAX_ENTRY_CHARS: usize = 1500;
    pub const MAX_OPEN_QUESTIONS: usize = 30;
    pub const MAX_REQUIREMENT_LINES: usize = 60;

    pub fn check(kind: Kind, content: &str) -> Report {
        let mut report = Report::default();
        if kind == Kind::Summary {
            match Summary::validate(content) {
                Err(errors) => report.errors = errors,
                Ok(summary) if summary.omp_session.is_none() => report
                    .errors
                    .push("the last line must be `omp session: <id>`".to_owned()),
                Ok(_) => {}
            }
            return report;
        }
        if kind == Kind::Brief {
            return report;
        }
        let first = content.lines().next().unwrap_or("");
        if first
            .strip_prefix("# ")
            .is_none_or(|title| title.trim().is_empty())
        {
            report
                .errors
                .push("the first line must be `# Title`".to_owned());
        }
        if content.lines().skip(1).any(|line| line.starts_with("# ")) {
            report
                .errors
                .push("one idea per file: a second `# ` title belongs in its own file".to_owned());
        }
        let decision = matches!(kind, Kind::ProductDecision | Kind::TechDecision);
        if decision && !Self::paragraphs(content).any(|p| p.starts_with("Decided:")) {
            report
                .errors
                .push("a decision needs a paragraph starting with `Decided:`".to_owned());
        }
        let chars = content.chars().count();
        if (decision || kind == Kind::Knowledge) && chars > Self::MAX_ENTRY_CHARS {
            report.warnings.push(format!(
                "over budget: {chars} characters, keep it under {}; compact it",
                Self::MAX_ENTRY_CHARS
            ));
        }
        if kind == Kind::OpenQuestions {
            let items = content.lines().filter(|line| Self::is_item(line)).count();
            if items > Self::MAX_OPEN_QUESTIONS {
                report.warnings.push(format!(
                    "over budget: {items} questions, keep at most {}; remove answered ones",
                    Self::MAX_OPEN_QUESTIONS
                ));
            }
        }
        if kind == Kind::Requirements {
            let lines = content.lines().count();
            if lines > Self::MAX_REQUIREMENT_LINES {
                report.warnings.push(format!(
                    "over budget: {lines} lines, keep at most {}; compact it",
                    Self::MAX_REQUIREMENT_LINES
                ));
            }
        }
        report
    }

    /// Blank-line separated blocks, trimmed, empty ones skipped.
    pub fn paragraphs(content: &str) -> impl Iterator<Item = &str> {
        content
            .split("\n\n")
            .map(str::trim)
            .filter(|p| !p.is_empty())
    }

    fn is_item(line: &str) -> bool {
        let line = line.trim_start();
        line.starts_with("- ")
            || line.starts_with("* ")
            || line
                .split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// A valid wrap summary (from eclips `/wrap`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Summary {
    pub result: WrapResult,
    /// The last line `omp session: <id>`: required by `memory put`, only recommended by wrap.
    pub omp_session: Option<String>,
}

impl Summary {
    pub const MAX_PARAGRAPHS: usize = 5;

    /// Line 1 `Result: success|cancelled|error`, then a non-empty body of at most 5 paragraphs,
    /// then `omp session: <id>`. Used by `memory put` and by wrap before its point of no return.
    pub fn validate(text: &str) -> Result<Summary, Vec<String>> {
        let mut errors = Vec::new();
        let lines: Vec<&str> = text.trim_end().lines().collect();
        let result = match lines
            .first()
            .and_then(|line| line.strip_prefix("Result:"))
            .map(str::trim)
            .map(str::parse::<WrapResult>)
        {
            Some(Ok(result)) => Some(result),
            _ => {
                errors.push("line 1 must be `Result: success|cancelled|error`".to_owned());
                None
            }
        };
        let session = lines
            .last()
            .filter(|_| lines.len() > 1)
            .and_then(|line| line.strip_prefix("omp session:"))
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let end = lines.len() - usize::from(session.is_some());
        let body = lines.get(1..end).unwrap_or_default().join("\n");
        let paragraphs = Format::paragraphs(&body).count();
        if paragraphs == 0 {
            errors.push("the summary has no body".to_owned());
        }
        if paragraphs > Self::MAX_PARAGRAPHS {
            errors.push(format!(
                "{paragraphs} paragraphs between the result and the session line; at most {}",
                Self::MAX_PARAGRAPHS
            ));
        }
        match result {
            Some(result) if errors.is_empty() => Ok(Summary {
                result,
                omp_session: session.map(str::to_owned),
            }),
            _ => Err(errors),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Format, Summary, WrapResult};
    use crate::tree::Kind;

    #[test]
    fn a_decision_needs_a_title_and_decided_and_one_idea() {
        let good = "# Store\n\nDecided: queue-only writes.\n";
        assert_eq!(Format::check(Kind::TechDecision, good).errors.len(), 0);
        let report = Format::check(Kind::TechDecision, "Store\n\n# Other\n");
        assert_eq!(report.errors.len(), 3, "{report:?}");
        assert!(
            Format::check(Kind::Knowledge, "# Rex\n\nObserved with rex 2.1: x.\n")
                .errors
                .is_empty()
        );
    }

    #[test]
    fn budgets_warn_without_refusing() {
        let long = format!("# Big\n\n{}", "x".repeat(Format::MAX_ENTRY_CHARS));
        let report = Format::check(Kind::Knowledge, &long);
        assert!(report.errors.is_empty());
        assert_eq!(report.warnings.len(), 1);

        let questions = format!("# Open questions\n\n{}", "- why?\n".repeat(31));
        assert_eq!(
            Format::check(Kind::OpenQuestions, &questions)
                .warnings
                .len(),
            1
        );
        let numbered = format!("# Open questions\n\n{}", "1. why?\n".repeat(30));
        assert!(
            Format::check(Kind::OpenQuestions, &numbered)
                .warnings
                .is_empty()
        );

        let requirements = format!("# Requirements\n{}", "- r\n".repeat(60));
        assert_eq!(
            Format::check(Kind::Requirements, &requirements)
                .warnings
                .len(),
            1
        );
    }

    #[test]
    fn summaries_follow_the_wrap_format() {
        let ok = "Result: success\n\nGoal.\n\nDone.\n\nomp session: abc123\n";
        assert_eq!(
            Summary::validate(ok),
            Ok(Summary {
                result: WrapResult::Success,
                omp_session: Some("abc123".to_owned())
            })
        );
        let six = format!("Result: error\n\n{}omp session: x", "p\n\n".repeat(6));
        assert_eq!(Summary::validate(&six).unwrap_err().len(), 1);
        let bad = Summary::validate("Result: maybe\nomp session:").unwrap_err();
        assert_eq!(bad.len(), 1);
        assert_eq!(
            Format::check(Kind::Summary, "Result: success").errors.len(),
            1
        );
        // Wrap accepts a summary without the session line; `memory put` does not.
        let no_session = "Result: cancelled\n\nNot needed after all.\n";
        assert_eq!(Summary::validate(no_session).unwrap().omp_session, None);
        assert_eq!(Format::check(Kind::Summary, no_session).errors.len(), 1);
        let cascade = rexomp_domain::wrap::Wrap::cascade_summary("p");
        assert_eq!(
            Summary::validate(&cascade).unwrap().result,
            WrapResult::Cancelled
        );
    }
}
