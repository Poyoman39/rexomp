use std::path::Path;

use super::super::agent_bridge::guard::GuardScope;

const HEADERS: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

pub struct Patch;

impl Patch {
    /// The absolute paths `patch` writes. Codex trims header lines, so an indented one counts.
    pub fn paths(patch: &str, cwd: &Path) -> Vec<String> {
        patch
            .lines()
            .map(str::trim)
            .filter_map(|line| HEADERS.iter().find_map(|header| line.strip_prefix(header)))
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(|path| GuardScope::resolved(&cwd.join(path)).display().to_string())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Patch;

    #[test]
    fn every_header_of_a_recorded_patch_gives_its_path() {
        let patch = "*** Begin Patch\n*** Add File: a dir/new.txt\n+x\n*** Update File: old.txt\n*** Move to: moved.txt\n@@\n-a\n+b\n*** Delete File: del.txt\n*** End Patch";
        assert_eq!(
            Patch::paths(patch, Path::new("/w")),
            [
                "/w/a dir/new.txt",
                "/w/old.txt",
                "/w/moved.txt",
                "/w/del.txt"
            ]
        );
    }

    #[test]
    fn absolute_parent_and_indented_paths_resolve_and_added_text_is_no_header() {
        let patch = "*** Begin Patch\n  *** Add File: /etc/x  \n+*** Add File: text.txt\n*** Delete File: ../up\n*** Update File: local://../../y\n*** End Patch";
        assert_eq!(
            Patch::paths(patch, Path::new("/w/sub")),
            ["/etc/x", "/w/up", "/w/y"]
        );
        assert!(Patch::paths("*** Begin Patch\n*** End Patch", Path::new("/w")).is_empty());
    }
}
