//! Pure helpers for folder-map search, breadcrumbs, and keyboard navigation.
//! Host-tested; no Windows calls.

use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};

use crate::filestools::UsageNode;

/// Maximum number of folder search matches kept for the UI to cycle through.
pub const FOLDER_SEARCH_LIMIT: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderSearchResult {
    pub matches: Vec<PathBuf>,
    pub total: usize,
}

fn collect_folder_matches(
    nodes: &[UsageNode],
    query: &str,
    limit: usize,
    discovered: &mut usize,
    candidates: &mut BinaryHeap<(u8, usize, usize, PathBuf)>,
    total: &mut usize,
) {
    for node in nodes {
        let lower_name = node.name.to_lowercase();
        let rank = if lower_name == query {
            Some(0u8)
        } else if lower_name.starts_with(query) {
            Some(1u8)
        } else if lower_name.contains(query) {
            Some(2u8)
        } else {
            None
        };
        if let Some(rank) = rank {
            *total = total.saturating_add(1);
            let candidate = (
                rank,
                lower_name.chars().count(),
                *discovered,
                node.path.clone(),
            );
            // Keep only the best `limit` candidates so a broad query does not
            // clone or sort paths for every match in a large tree.
            if candidates.len() < limit {
                candidates.push(candidate);
            } else if candidates.peek().is_some_and(|worst| candidate < *worst) {
                candidates.pop();
                candidates.push(candidate);
            }
        }
        *discovered = discovered.saturating_add(1);
        collect_folder_matches(&node.children, query, limit, discovered, candidates, total);
    }
}

/// Find folders whose names contain `query`, case-insensitively. Top-level
/// root nodes are skipped so the drive name does not flood results. Exact
/// matches come first, then prefix matches, then substring matches; ties go to
/// shorter names and then tree order.
pub fn search_folders(
    roots: &[UsageNode],
    query: &str,
    limit: usize,
) -> FolderSearchResult {
    let query = query.trim().to_lowercase();
    if query.is_empty() || limit == 0 {
        return FolderSearchResult::default();
    }
    let mut candidates = BinaryHeap::with_capacity(limit.saturating_add(1));
    let mut total = 0usize;
    let mut discovered = 0usize;
    for root in roots {
        collect_folder_matches(
            &root.children,
            &query,
            limit,
            &mut discovered,
            &mut candidates,
            &mut total,
        );
    }
    FolderSearchResult {
        matches: candidates
            .into_sorted_vec()
            .into_iter()
            .map(|(_, _, _, path)| path)
            .collect(),
        total,
    }
}

/// Move between matches, wrapping at both ends. Returns `None` when there are
/// no matches. An out-of-range current index is clamped before stepping.
pub fn step_search_match(index: usize, count: usize, backwards: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let current = index.min(count - 1);
    if backwards {
        Some(if current == 0 { count - 1 } else { current - 1 })
    } else {
        Some((current + 1) % count)
    }
}

fn find_breadcrumb(
    nodes: &[UsageNode],
    target: &Path,
    trail: &mut Vec<(PathBuf, String)>,
) -> bool {
    for node in nodes {
        trail.push((node.path.clone(), node.name.clone()));
        if node.path == target {
            return true;
        }
        if find_breadcrumb(&node.children, target, trail) {
            return true;
        }
        trail.pop();
    }
    false
}

/// Root-to-target folder path with each node's display name. Returns an empty
/// list when `target` is not in the tree.
pub fn folder_breadcrumb(roots: &[UsageNode], target: &Path) -> Vec<(PathBuf, String)> {
    let mut trail = Vec::new();
    if find_breadcrumb(roots, target, &mut trail) {
        trail
    } else {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NavRect {
    pub fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }
}

fn gap_1d(a_start: f32, a_end: f32, b_start: f32, b_end: f32) -> f32 {
    if a_end < b_start {
        b_start - a_end
    } else if b_end < a_start {
        a_start - b_end
    } else {
        0.0
    }
}

/// Pick the nearest rectangle in `direction` from the center of `current`.
/// Candidates must lie strictly in that direction on the primary axis. The
/// score is the primary center distance plus twice the secondary-axis gap
/// between the two rectangles (zero when their projections overlap), so
/// aligned neighbors usually win. Ties go to the lower index.
pub fn next_spatial(
    current: usize,
    items: &[NavRect],
    direction: NavDirection,
) -> Option<usize> {
    let origin = *items.get(current)?;
    if !origin.is_valid() {
        return None;
    }
    let (ox, oy) = origin.center();
    let mut best: Option<(f32, usize)> = None;
    for (index, rect) in items.iter().enumerate() {
        if index == current || !rect.is_valid() {
            continue;
        }
        let (cx, cy) = rect.center();
        let dx = cx - ox;
        let dy = cy - oy;
        let (primary, secondary_gap) = match direction {
            NavDirection::Left if dx < 0.0 => (
                -dx,
                gap_1d(oy - origin.h / 2.0, oy + origin.h / 2.0, cy - rect.h / 2.0, cy + rect.h / 2.0),
            ),
            NavDirection::Right if dx > 0.0 => (
                dx,
                gap_1d(oy - origin.h / 2.0, oy + origin.h / 2.0, cy - rect.h / 2.0, cy + rect.h / 2.0),
            ),
            NavDirection::Up if dy < 0.0 => (
                -dy,
                gap_1d(ox - origin.w / 2.0, ox + origin.w / 2.0, cx - rect.w / 2.0, cx + rect.w / 2.0),
            ),
            NavDirection::Down if dy > 0.0 => (
                dy,
                gap_1d(ox - origin.w / 2.0, ox + origin.w / 2.0, cx - rect.w / 2.0, cx + rect.w / 2.0),
            ),
            _ => continue,
        };
        let score = primary + secondary_gap * 2.0;
        if best.map_or(true, |(best_score, best_index)| {
            score.total_cmp(&best_score).is_lt() || (score == best_score && index < best_index)
        }) {
            best = Some((score, index));
        }
    }
    best.map(|(_, index)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filestools::{UsageFile, UsageNode};

    fn node(path: &str, name: &str, children: Vec<UsageNode>) -> UsageNode {
        UsageNode {
            path: PathBuf::from(path),
            name: name.to_string(),
            size: 0,
            files: 0,
            children,
            file_entries: Vec::new(),
            removed: false,
            deleted: false,
            deleted_files: 0,
        }
    }

    fn sample_tree() -> Vec<UsageNode> {
        let shows = node(
            "root/jellyfin/shows",
            "Shows",
            vec![
                node("root/jellyfin/shows/masterchef", "Masterchef", Vec::new()),
                node("root/jellyfin/shows/shows extras", "Shows Extras", Vec::new()),
                node("root/jellyfin/shows/show", "Show", Vec::new()),
            ],
        );
        let movies = node(
            "root/jellyfin/movies",
            "Movies",
            vec![
                node("root/jellyfin/movies/my shows", "My Shows", Vec::new()),
                node(
                    "root/jellyfin/movies/other",
                    "Other",
                    vec![node("root/jellyfin/movies/other/shows", "shows", Vec::new())],
                ),
            ],
        );
        let jellyfin = node("root/jellyfin", "Jellyfin", vec![movies, shows]);
        vec![node("root", "root", vec![jellyfin])]
    }

    #[test]
    fn search_ranks_exact_then_prefix_then_substring_and_shorter_names() {
        let result = search_folders(&sample_tree(), "SHOWS", 200);
        assert_eq!(
            result.matches,
            vec![
                PathBuf::from("root/jellyfin/movies/other/shows"),
                PathBuf::from("root/jellyfin/shows"),
                PathBuf::from("root/jellyfin/shows/shows extras"),
                PathBuf::from("root/jellyfin/movies/my shows"),
            ]
        );
        assert_eq!(result.total, 4);
    }

    #[test]
    fn search_ignores_unicode_case() {
        let tree = vec![node(
            "root",
            "root",
            vec![
                node("root/cafe", "Café", Vec::new()),
                node("root/cafe-archive", "CAFÉ Archive", Vec::new()),
                node("root/other", "Other", Vec::new()),
            ],
        )];
        let result = search_folders(&tree, "café", 200);
        assert_eq!(
            result.matches,
            vec![PathBuf::from("root/cafe"), PathBuf::from("root/cafe-archive")]
        );
        assert_eq!(result.total, 2);
        let upper = search_folders(&tree, "CAFÉ ARCHIVE", 200);
        assert_eq!(upper.matches, vec![PathBuf::from("root/cafe-archive")]);
    }

    #[test]
    fn search_trims_query_excludes_roots_and_handles_empty_or_zero_limit() {
        let tree = sample_tree();
        let result = search_folders(&tree, "  jelly  ", 200);
        assert_eq!(result.matches, vec![PathBuf::from("root/jellyfin")]);
        assert_eq!(result.total, 1);
        // The drive root named "root" must not match.
        assert!(search_folders(&tree, "root", 200).matches.is_empty());
        assert_eq!(search_folders(&tree, "   ", 200), FolderSearchResult::default());
        assert_eq!(search_folders(&tree, "shows", 0), FolderSearchResult::default());
    }

    #[test]
    fn search_caps_matches_but_reports_full_total() {
        let result = search_folders(&sample_tree(), "shows", 2);
        assert_eq!(
            result.matches,
            vec![
                PathBuf::from("root/jellyfin/movies/other/shows"),
                PathBuf::from("root/jellyfin/shows"),
            ]
        );
        assert_eq!(result.total, 4);
    }

    #[test]
    fn search_does_not_match_file_names_or_paths() {
        let mut root = node(
            "root",
            "root",
            vec![node("root/alpha", "Alpha", Vec::new())],
        );
        root.children[0].file_entries.push(UsageFile {
            name: "shows.mkv".to_string(),
            size: 10,
            deleted: false,
        });
        let result = search_folders(std::slice::from_ref(&root), "shows", 200);
        assert!(result.matches.is_empty());
        assert_eq!(result.total, 0);
    }

    #[test]
    fn step_search_match_wraps_and_handles_empty_or_large_index() {
        assert_eq!(step_search_match(0, 0, false), None);
        assert_eq!(step_search_match(0, 0, true), None);
        assert_eq!(step_search_match(0, 3, false), Some(1));
        assert_eq!(step_search_match(2, 3, false), Some(0));
        assert_eq!(step_search_match(0, 3, true), Some(2));
        assert_eq!(step_search_match(1, 3, true), Some(0));
        assert_eq!(step_search_match(99, 3, false), Some(0));
        assert_eq!(step_search_match(99, 3, true), Some(1));
    }

    #[test]
    fn breadcrumb_returns_root_to_target_or_empty_when_missing() {
        let roots = sample_tree();
        let crumb = folder_breadcrumb(&roots, Path::new("root/jellyfin/shows/masterchef"));
        let names: Vec<&str> = crumb.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names, vec!["root", "Jellyfin", "Shows", "Masterchef"]);
        assert_eq!(crumb[0].0, PathBuf::from("root"));
        assert_eq!(
            crumb[3].0,
            PathBuf::from("root/jellyfin/shows/masterchef")
        );
        assert_eq!(
            folder_breadcrumb(&roots, Path::new("root")),
            vec![(PathBuf::from("root"), "root".to_string())]
        );
        assert!(folder_breadcrumb(&roots, Path::new("root/missing")).is_empty());
    }

    fn grid() -> Vec<NavRect> {
        vec![
            NavRect { x: 0.0, y: 0.0, w: 100.0, h: 50.0 },
            NavRect { x: 120.0, y: 0.0, w: 100.0, h: 50.0 },
            NavRect { x: 240.0, y: 0.0, w: 100.0, h: 50.0 },
            NavRect { x: 0.0, y: 80.0, w: 100.0, h: 50.0 },
            NavRect { x: 120.0, y: 80.0, w: 100.0, h: 50.0 },
            NavRect { x: 240.0, y: 80.0, w: 100.0, h: 50.0 },
        ]
    }

    #[test]
    fn spatial_moves_along_rows_and_columns() {
        let items = grid();
        assert_eq!(next_spatial(1, &items, NavDirection::Right), Some(2));
        assert_eq!(next_spatial(2, &items, NavDirection::Left), Some(1));
        assert_eq!(next_spatial(1, &items, NavDirection::Down), Some(4));
        assert_eq!(next_spatial(4, &items, NavDirection::Up), Some(1));
        assert_eq!(next_spatial(0, &items, NavDirection::Left), None);
        assert_eq!(next_spatial(0, &items, NavDirection::Up), None);
        assert_eq!(next_spatial(2, &items, NavDirection::Right), None);
    }

    #[test]
    fn spatial_prefers_overlapping_neighbor_on_diagonal() {
        let items = grid();
        // From below-left, moving right should stay on the same row.
        assert_eq!(next_spatial(3, &items, NavDirection::Right), Some(4));
        // Moving up from the middle of the bottom row picks the aligned item.
        assert_eq!(next_spatial(4, &items, NavDirection::Up), Some(1));
    }

    #[test]
    fn spatial_prefers_secondary_overlap_over_far_off_axis_item() {
        let items = vec![
            NavRect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 },
            NavRect { x: 150.0, y: 0.0, w: 100.0, h: 40.0 },
            NavRect { x: 110.0, y: 200.0, w: 100.0, h: 40.0 },
        ];
        // The aligned item is slightly farther right but overlaps vertically.
        assert_eq!(next_spatial(0, &items, NavDirection::Right), Some(1));
    }

    #[test]
    fn spatial_ignores_invalid_rects_and_current() {
        let items = vec![
            NavRect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 },
            NavRect { x: 120.0, y: 0.0, w: 0.0, h: 40.0 },
            NavRect { x: f32::NAN, y: 0.0, w: 20.0, h: 20.0 },
            NavRect { x: 140.0, y: 0.0, w: 100.0, h: 40.0 },
        ];
        assert_eq!(next_spatial(0, &items, NavDirection::Right), Some(3));
        assert_eq!(next_spatial(1, &items, NavDirection::Right), None);
        assert_eq!(next_spatial(99, &items, NavDirection::Right), None);
        assert_eq!(next_spatial(0, &[], NavDirection::Right), None);
    }
}
