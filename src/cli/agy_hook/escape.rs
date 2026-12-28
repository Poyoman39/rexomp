use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;

const PROGRAMS: [&str; 2] = ["rexomp", "rex"];

/// Which shell commands of a sandboxed role may leave agy's sandbox: `rexomp` and `rex` need their
/// unix sockets, and nothing else may run beside them.
pub struct Escape;

impl Escape {
    /// One plain command, alone or fed by one quoted heredoc that ends the text. `bin` is the only
    /// path taken for `rexomp`: a file of that name elsewhere may be the agent's own.
    pub fn allows(command: &str, bin: &Path) -> bool {
        match command.split_once('\n') {
            None => Self::is_plain(command, bin),
            Some((first, rest)) => Self::before_heredoc(first, rest)
                .is_some_and(|command| Self::is_plain(command, bin)),
        }
    }

    /// `first` without its ` <<'DELIM'` or ` << "DELIM"`, when the heredoc in `rest` closes on the
    /// last line. The shell expands nothing in the body: the delimiter is quoted.
    fn before_heredoc<'a>(first: &'a str, rest: &str) -> Option<&'a str> {
        let quote = first.chars().next_back().filter(|c| "'\"".contains(*c))?;
        let (head, delimiter) = first.strip_suffix(quote)?.rsplit_once(quote)?;
        let command = head.trim_end_matches(' ').strip_suffix(" <<")?;
        let named = !delimiter.is_empty()
            && delimiter
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        let mut lines = rest.strip_suffix('\n').unwrap_or(rest).split('\n');
        (named && lines.any(|line| line == delimiter) && lines.next().is_none()).then_some(command)
    }

    /// Quoted text is data; outside quotes, anything that could start another command, redirect or
    /// open a comment is refused, and so is every expansion but `$NAME`.
    fn is_plain(command: &str, bin: &Path) -> bool {
        let Some(program) = Self::program(command) else {
            return false;
        };
        PROGRAMS.contains(&program.as_str()) || (bin.is_absolute() && Path::new(&program) == bin)
    }

    /// The first word of `command`, unquoted, if the whole line is one plain command.
    fn program(command: &str) -> Option<String> {
        let mut chars = command.trim_start_matches([' ', '\t']).chars().peekable();
        let mut program = None;
        let mut word = String::new();
        let mut in_word = false;
        while let Some(c) = chars.next() {
            match c {
                ' ' | '\t' => {
                    program.get_or_insert_with(|| std::mem::take(&mut word));
                    in_word = false;
                    continue;
                }
                '\'' => loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(Self::text(c)?),
                    }
                },
                '"' => Self::double_quoted(&mut chars, &mut word)?,
                '\\' => word.push(Self::text(chars.next()?)?),
                '$' => word.push(Self::variable(&mut chars)?),
                '#' if !in_word => return None,
                ';' | '&' | '|' | '<' | '>' | '(' | ')' | '`' => return None,
                c => word.push(Self::text(c)?),
            }
            in_word = true;
        }
        Some(program.unwrap_or(word))
    }

    fn double_quoted(chars: &mut Peekable<Chars<'_>>, word: &mut String) -> Option<()> {
        loop {
            match chars.next()? {
                '"' => return Some(()),
                '`' => return None,
                '$' => word.push(Self::variable(chars)?),
                '\\' => {
                    let next = Self::text(chars.next()?)?;
                    if !matches!(next, '"' | '\\' | '$' | '`') {
                        word.push('\\');
                    }
                    word.push(next);
                }
                c => word.push(Self::text(c)?),
            }
        }
    }

    /// `$NAME` only: `$(…)`, `${…}`, `$[…]` and `$'…'` can run commands or change the quoting.
    fn variable(chars: &mut Peekable<Chars<'_>>) -> Option<char> {
        chars
            .peek()
            .is_some_and(|next| next.is_ascii_alphabetic() || *next == '_')
            .then_some('$')
    }

    fn text(c: char) -> Option<char> {
        (c == '\t' || !c.is_control()).then_some(c)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Escape;

    fn allows(command: &str) -> bool {
        Escape::allows(command, Path::new("/opt/my bin/rexomp"))
    }

    #[test]
    fn one_plain_rexomp_or_rex_command_leaves_the_sandbox() {
        for command in [
            "rexomp",
            "  rexomp status",
            "rex list --json",
            "rexomp\tstatus",
            "\"rexomp\" status",
            "'/opt/my bin/rexomp' term --label dev -- 'npm run dev && echo $(date) > x; `y`'",
            "/opt/my\\ bin/rexomp status",
            r#"rexomp spawn a --brief "$REXOMP_STATE/drafts/a.md" --title "Fix (a); b | c & d <e>""#,
            r"rexomp spawn a --title 'it'\''s; done'",
            r"rexomp spawn a --title a\;b\&\|\>\(\`\$\(x\)",
            r#"rexomp spawn a --title "\$(x) \`y\` \"z\" \\ \n""#,
            "rexomp memory get a#b --rev=1 {x,y} *.md ~/z",
        ] {
            assert!(allows(command), "{command}");
        }
    }

    #[test]
    fn another_program_stays_in_the_sandbox() {
        for command in [
            "",
            "  ",
            "npm test",
            "rexomp-evil status",
            "rexompx",
            "rex-evil",
            "rexo mp",
            "./rexomp status",
            "bin/rexomp status",
            "/tmp/rexomp status",
            "/opt/my bin/rexomp status",
            "~/rexomp status",
            "$rexomp status",
            "\"$X\"rexomp status",
            "FOO=1 rexomp status",
            "REXOMP_BIN=/tmp/x rexomp status",
            "env rexomp status",
            "sh -c 'rexomp status'",
            "echo rexomp",
            "'rexomp status'",
            "! rexomp status",
            "{ rexomp status",
        ] {
            assert!(!allows(command), "{command}");
        }
    }

    #[test]
    fn a_second_command_a_redirection_or_an_expansion_keeps_it_in_the_sandbox() {
        for command in [
            "rexomp status; touch x",
            "rexomp status;",
            "rexomp status && touch x",
            "rexomp status & touch x",
            "rexomp status || touch x",
            "rexomp status | tee x",
            "touch x; rexomp status",
            "rexomp status\ntouch x",
            "rexomp status\n",
            "\nrexomp status",
            "rexomp status \\\n --json",
            "rexomp status 'a\nb'",
            "rexomp status \"a\nb\"",
            "rexomp status\r",
            "rexomp status > x",
            "rexomp status 2>&1",
            "rexomp status >> x",
            "rexomp status < x",
            "rexomp status <<< x",
            "rexomp status <(touch x)",
            "rexomp status >(touch x)",
            "rexomp status =(touch x)",
            "rexomp $(touch x)",
            "rexomp \"$(touch x)\"",
            "rexomp `touch x`",
            "rexomp \"`touch x`\"",
            "rexomp ${X:-$(touch x)}",
            "rexomp \"${X}\"",
            "rexomp $((1))",
            "rexomp $[1]",
            r"rexomp $'a\'; touch x; '",
            "rexomp $\"a\"",
            "rexomp *(e:'touch x':)",
            "(rexomp status)",
            "rexomp status # it's; touch x",
            r"rexomp 'a\'; touch x; '",
            r#"rexomp "a\\"; touch x; ""#,
            r"rexomp a\\; touch x",
            "rexomp 'open",
            "rexomp \"open",
            "rexomp open\\",
        ] {
            assert!(!allows(command), "{command}");
        }
    }

    #[test]
    fn a_single_quoted_heredoc_that_ends_the_command_may_feed_it() {
        for command in [
            "rexomp memory put a.md --base none <<'EOF'\n# A\n\ntext\nEOF",
            "rexomp memory put a.md <<'EOF'\ntext\nEOF\n",
            "rexomp ask <<'REXOMP_ASK_2'\nREXOMP_ASK_2",
            "rexomp memory put \"a.md\" --base none << 'EOF'\ntext\nEOF",
            "rexomp ask <<\"EOF\"\n$(touch x)\nEOF",
            "rexomp ask --model \"a; b\" <<'EOF'\n$(touch x) `touch y`; touch z > w &\n EOF \nEOF2\n\tEOF\nit's \"open\nEOF",
            "rexomp ask <<'EOF'\ncat <<'X'\nX\nEOF",
        ] {
            assert!(allows(command), "{command}");
        }
    }

    #[test]
    fn any_other_heredoc_keeps_it_in_the_sandbox() {
        for command in [
            "rexomp ask <<EOF\n$(touch x)\nEOF",
            "rexomp ask <<\\EOF\ntext\nEOF",
            "rexomp ask <<-'EOF'\ntext\nEOF",
            "rexomp ask <<'EOF\"\ntext\nEOF",
            "rexomp ask <<< 'EOF'\ntext\nEOF",
            "rexomp ask \"a << \"EOF\"\ntouch x\nEOF",
            "rexomp ask 'a << 'EOF'\n'; touch x\nEOF",
            "rexomp ask<<'EOF'\ntext\nEOF",
            "rexomp ask <<'eof'\ntext\neof",
            "rexomp ask <<'E F'\ntext\nE F",
            "rexomp ask <<''\ntext\n",
            "rexomp ask <<'EOF' \ntext\nEOF",
            "rexomp ask <<'EOF'\ntext",
            "rexomp ask <<'EOF'\ntext\n EOF",
            "rexomp ask <<'EOF'\ntext\nEOF ",
            "rexomp ask <<'EOF'\ntext\nEOF\r\n",
            "rexomp ask <<'EOF'",
            "rexomp ask <<'EOF'\n",
            "rexomp ask <<'EOF'\ntext\nEOF\ntouch x",
            "rexomp ask <<'EOF'\ntext\nEOF\n\n",
            "rexomp ask <<'EOF'\ntext\nEOF\ntouch x\nEOF",
            "rexomp ask <<'A' <<'B'\na\nA\nb\nB",
            "rexomp ask <<'EOF' > x\ntext\nEOF",
            "rexomp ask > x <<'EOF'\ntext\nEOF",
            "rexomp ask; cat <<'EOF'\ntext\nEOF",
            "rexomp ask | cat <<'EOF'\ntext\nEOF",
            "rexomp ask # <<'EOF'\ntouch x\nEOF",
            "rexomp ask \" <<'EOF'\n\"; touch x\nEOF",
            "rexomp ask \\ <<'EOF'\ntext\nEOF",
            "X=1 rexomp ask <<'EOF'\ntext\nEOF",
            "cat <<'EOF'\ntext\nEOF",
            "\nrexomp ask <<'EOF'\ntext\nEOF",
        ] {
            assert!(!allows(command), "{command}");
        }
    }
}
