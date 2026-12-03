use std::collections::{BTreeMap, HashSet};

#[derive(Debug, PartialEq)]
pub enum TreeNode {
    Folder {
        name: String,
        path: String,
        children: Vec<TreeNode>,
    },
    File {
        name: String,
        file: usize,
    },
}

#[derive(Debug, PartialEq)]
pub struct TreeRow<'a> {
    pub depth: usize,
    pub entry: TreeEntry<'a>,
}

#[derive(Debug, PartialEq)]
pub enum TreeEntry<'a> {
    Folder {
        name: &'a str,
        path: &'a str,
        collapsed: bool,
    },
    File {
        name: &'a str,
        file: usize,
    },
}

type Entry<'a> = (usize, &'a [&'a str]);

pub fn build_tree(paths: &[&str]) -> Vec<TreeNode> {
    let components: Vec<Vec<&str>> = paths.iter().map(|path| path.split('/').collect()).collect();
    let entries: Vec<Entry> = components
        .iter()
        .enumerate()
        .map(|(file, parts)| (file, parts.as_slice()))
        .collect();
    build_level("", entries)
}

pub fn flatten_tree<'a>(nodes: &'a [TreeNode], collapsed: &HashSet<String>) -> Vec<TreeRow<'a>> {
    flatten_level(nodes, collapsed, 0)
}

fn build_level(prefix: &str, entries: Vec<Entry>) -> Vec<TreeNode> {
    let (leaves, nested): (Vec<Entry>, Vec<Entry>) =
        entries.into_iter().partition(|(_, parts)| parts.len() == 1);
    let groups = nested.into_iter().fold(
        BTreeMap::<&str, Vec<Entry>>::new(),
        |mut groups, (file, parts)| {
            groups
                .entry(parts[0])
                .or_default()
                .push((file, &parts[1..]));
            groups
        },
    );
    let files: BTreeMap<&str, usize> = leaves
        .into_iter()
        .map(|(file, parts)| (parts[0], file))
        .collect();
    let folders = groups.into_iter().map(|(name, group)| {
        let path = format!("{prefix}{name}/");
        let children = build_level(&path, group);
        compact_folder(name.to_string(), path, children)
    });
    folders
        .chain(files.into_iter().map(|(name, file)| TreeNode::File {
            name: name.to_string(),
            file,
        }))
        .collect()
}

fn compact_folder(name: String, path: String, children: Vec<TreeNode>) -> TreeNode {
    match <[TreeNode; 1]>::try_from(children) {
        Ok(
            [
                TreeNode::Folder {
                    name: child_name,
                    path: child_path,
                    children,
                },
            ],
        ) => TreeNode::Folder {
            name: format!("{name}/{child_name}"),
            path: child_path,
            children,
        },
        Ok([only]) => TreeNode::Folder {
            name,
            path,
            children: vec![only],
        },
        Err(children) => TreeNode::Folder {
            name,
            path,
            children,
        },
    }
}

fn flatten_level<'a>(
    nodes: &'a [TreeNode],
    collapsed: &HashSet<String>,
    depth: usize,
) -> Vec<TreeRow<'a>> {
    nodes
        .iter()
        .flat_map(|node| match node {
            TreeNode::Folder {
                name,
                path,
                children,
            } => {
                let is_collapsed = collapsed.contains(path);
                let row = TreeRow {
                    depth,
                    entry: TreeEntry::Folder {
                        name,
                        path,
                        collapsed: is_collapsed,
                    },
                };
                let nested = if is_collapsed {
                    Vec::new()
                } else {
                    flatten_level(children, collapsed, depth + 1)
                };
                std::iter::once(row).chain(nested).collect::<Vec<_>>()
            }
            TreeNode::File { name, file } => vec![TreeRow {
                depth,
                entry: TreeEntry::File { name, file: *file },
            }],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summarize(rows: &[TreeRow]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let label = match &row.entry {
                    TreeEntry::Folder {
                        name, collapsed, ..
                    } => format!("{}{name}", if *collapsed { "▸ " } else { "▾ " }),
                    TreeEntry::File { name, file } => format!("{name} #{file}"),
                };
                format!("{}{label}", "  ".repeat(row.depth))
            })
            .collect()
    }

    #[test]
    fn builds_sorted_compacted_tree() {
        let paths = [
            "lemapp/imports/modules/lemds/doc/overview.mdx",
            "README.md",
            "lemapp/imports/modules/lemds/doc/components-overview.mdx",
            "src/main.rs",
            "src/ui/panel.rs",
            "Cargo.toml",
        ];
        let tree = build_tree(&paths);
        assert_eq!(
            summarize(&flatten_tree(&tree, &HashSet::new())),
            vec![
                "▾ lemapp/imports/modules/lemds/doc",
                "  components-overview.mdx #2",
                "  overview.mdx #0",
                "▾ src",
                "  ▾ ui",
                "    panel.rs #4",
                "  main.rs #3",
                "Cargo.toml #5",
                "README.md #1",
            ]
        );
        let collapsed = HashSet::from(["src/".to_string()]);
        assert_eq!(
            summarize(&flatten_tree(&tree, &collapsed)),
            vec![
                "▾ lemapp/imports/modules/lemds/doc",
                "  components-overview.mdx #2",
                "  overview.mdx #0",
                "▸ src",
                "Cargo.toml #5",
                "README.md #1",
            ]
        );
    }
}
