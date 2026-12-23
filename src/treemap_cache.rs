//! Owned cache for folder-map layout chunks so repaint does not rerun layout.
//! Host-tested; no Windows calls.

use std::path::PathBuf;

use crate::filestools::{self, TreemapChunk, TreemapChunkKind, TreemapRect, UsageNode};

/// An owned copy of one `filestools::TreemapChunk`, safe to keep between UI
/// frames without borrowing the usage tree.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedTreemapChunk {
    pub rect: TreemapRect,
    pub depth: usize,
    pub top_index: usize,
    pub kind: TreemapChunkKind,
    pub folder_path: PathBuf,
    pub label: String,
    pub container_name: String,
    pub container_size: u64,
    pub size: u64,
    pub header_height: f32,
    pub has_children: bool,
    pub removed: bool,
    pub deleted: bool,
    pub deleted_inside: bool,
    pub unshown_deleted: bool,
    pub item_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    path: PathBuf,
    revision: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// Cache for the nested folder map layout. The layout is rebuilt only when the
/// selected folder path, the scan revision, or the map bounds change.
pub struct TreemapCache {
    key: Option<CacheKey>,
    chunks: Vec<CachedTreemapChunk>,
    builds: u64,
}

impl Default for TreemapCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TreemapCache {
    pub fn new() -> Self {
        Self {
            key: None,
            chunks: Vec::new(),
            builds: 0,
        }
    }

    /// Return the cached chunks, rebuilding from `filestools` when the selected
    /// folder, scan revision, or map bounds changed.
    pub fn chunks<'a>(
        &'a mut self,
        selected: &UsageNode,
        revision: u64,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> &'a [CachedTreemapChunk] {
        let key = CacheKey {
            path: selected.path.clone(),
            revision,
            x: x.to_bits(),
            y: y.to_bits(),
            width: width.to_bits(),
            height: height.to_bits(),
        };
        if self.key.as_ref() != Some(&key) {
            let built = filestools::usage_treemap_chunks(selected, x, y, width, height);
            self.chunks = built
                .iter()
                .map(|chunk| cached_chunk(chunk, selected))
                .collect();
            self.key = Some(key);
            self.builds = self.builds.saturating_add(1);
        }
        &self.chunks
    }

    /// Drop the cached chunks so the next call rebuilds. The build counter is
    /// kept for diagnostics.
    pub fn clear(&mut self) {
        self.key = None;
        self.chunks.clear();
    }

    /// Number of times the layout was actually rebuilt.
    pub fn build_count(&self) -> u64 {
        self.builds
    }
}

fn cached_chunk(chunk: &TreemapChunk<'_>, selected: &UsageNode) -> CachedTreemapChunk {
    let label = match chunk.kind {
        TreemapChunkKind::Folder => chunk.folder.name.clone(),
        TreemapChunkKind::File => chunk
            .file_index
            .and_then(|index| chunk.folder.file_entries.get(index))
            .map(|file| file.name.clone())
            .unwrap_or_else(|| "(file)".to_string()),
        TreemapChunkKind::Other => "other items".to_string(),
        TreemapChunkKind::DeletedItems => "(deleted items)".to_string(),
    };
    let container = chunk.parent.unwrap_or(selected);
    let container_name = container.name.clone();
    let container_size = container.size;
    CachedTreemapChunk {
        rect: chunk.rect,
        depth: chunk.depth,
        top_index: chunk.top_index,
        kind: chunk.kind,
        folder_path: chunk.folder.path.clone(),
        label,
        container_name,
        container_size,
        size: chunk.size,
        header_height: chunk.header_height,
        has_children: chunk.has_children,
        removed: chunk.removed,
        deleted: chunk.deleted,
        deleted_inside: chunk.deleted_inside,
        unshown_deleted: chunk.unshown_deleted,
        item_count: chunk.item_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filestools::UsageFile;

    fn usage_file(name: &str, size: u64) -> UsageFile {
        UsageFile {
            name: name.to_string(),
            size,
            deleted: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_node(
        path: PathBuf,
        name: &str,
        size: u64,
        files: u64,
        children: Vec<UsageNode>,
        file_entries: Vec<UsageFile>,
        removed: bool,
        deleted: bool,
        deleted_files: u64,
    ) -> UsageNode {
        UsageNode {
            path,
            name: name.to_string(),
            size,
            files,
            children,
            file_entries,
            removed,
            deleted,
            deleted_files,
        }
    }

    fn sample_tree() -> UsageNode {
        let movies = usage_node(
            PathBuf::from("scan").join("movies"),
            "Movies",
            1000,
            2,
            Vec::new(),
            vec![
                usage_file("film.mkv", 900),
                usage_file("poster.jpg", 100),
            ],
            false,
            false,
            0,
        );
        usage_node(
            PathBuf::from("scan"),
            "scan",
            1100,
            3,
            vec![movies],
            vec![usage_file("cover.jpg", 100)],
            false,
            false,
            0,
        )
    }

    #[test]
    fn treemap_cache_hits_same_key_and_returns_equal_data() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        assert_eq!(cache.build_count(), 0);
        let first = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0).to_vec();
        assert_eq!(cache.build_count(), 1);
        assert!(!first.is_empty());
        let second = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0).to_vec();
        assert_eq!(cache.build_count(), 1);
        assert_eq!(first, second);
    }

    #[test]
    fn treemap_cache_rebuilds_when_revision_changes() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        let _ = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0);
        let _ = cache.chunks(&root, 8, 0.0, 0.0, 600.0, 300.0);
        assert_eq!(cache.build_count(), 2);
        let _ = cache.chunks(&root, 8, 0.0, 0.0, 600.0, 300.0);
        assert_eq!(cache.build_count(), 2);
    }

    #[test]
    fn treemap_cache_rebuilds_when_folder_path_changes() {
        let root = sample_tree();
        let mut moved = sample_tree();
        moved.path = PathBuf::from("elsewhere");
        let mut cache = TreemapCache::new();
        let _ = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0);
        let _ = cache.chunks(&moved, 7, 0.0, 0.0, 600.0, 300.0);
        assert_eq!(cache.build_count(), 2);
    }

    #[test]
    fn treemap_cache_rebuilds_when_bounds_change() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        let _ = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0);
        let _ = cache.chunks(&root, 7, 10.0, 0.0, 600.0, 300.0);
        assert_eq!(cache.build_count(), 2);
        let _ = cache.chunks(&root, 7, 10.0, 0.0, 600.0, 320.0);
        assert_eq!(cache.build_count(), 3);
        let _ = cache.chunks(&root, 7, 10.0, 0.0, 640.0, 320.0);
        assert_eq!(cache.build_count(), 4);
        let _ = cache.chunks(&root, 7, 10.0, 5.0, 640.0, 320.0);
        assert_eq!(cache.build_count(), 5);
    }

    #[test]
    fn treemap_cache_clear_forces_a_rebuild() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        let first = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0).to_vec();
        cache.clear();
        assert!(cache.chunks.is_empty());
        assert!(cache.key.is_none());
        let second = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0).to_vec();
        assert_eq!(cache.build_count(), 2);
        assert_eq!(first, second);
    }

    #[test]
    fn treemap_cache_copies_labels_and_paths() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        let chunks = cache.chunks(&root, 7, 0.0, 0.0, 600.0, 300.0);
        let movies = chunks
            .iter()
            .find(|chunk| {
                chunk.kind == TreemapChunkKind::Folder
                    && chunk.depth == 0
                    && chunk.folder_path == PathBuf::from("scan").join("movies")
            })
            .expect("movies folder chunk");
        assert_eq!(movies.label, "Movies");
        assert_eq!(movies.container_name, "scan");
        assert_eq!(movies.container_size, 1100);
        assert_eq!(movies.size, 1000);
        assert!(movies.has_children);

        let cover = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File && chunk.label == "cover.jpg")
            .expect("cover file chunk");
        assert_eq!(cover.depth, 0);
        assert_eq!(cover.container_name, "scan");
        assert_eq!(cover.container_size, 1100);
        assert_eq!(cover.folder_path, PathBuf::from("scan"));
        assert_eq!(cover.item_count, 1);

        let film = chunks
            .iter()
            .find(|chunk| chunk.kind == TreemapChunkKind::File && chunk.label == "film.mkv")
            .expect("nested film file chunk");
        assert!(film.depth >= 1);
        assert_eq!(film.container_name, "Movies");
        assert_eq!(film.container_size, 1000);
        assert_eq!(film.folder_path, PathBuf::from("scan").join("movies"));
        assert_eq!(film.size, 900);
    }

    #[test]
    fn treemap_cache_caches_empty_layout_for_invalid_bounds() {
        let root = sample_tree();
        let mut cache = TreemapCache::new();
        assert!(cache.chunks(&root, 1, 0.0, 0.0, 0.0, 100.0).is_empty());
        assert_eq!(cache.build_count(), 1);
        assert!(cache.chunks(&root, 1, 0.0, 0.0, 0.0, 100.0).is_empty());
        assert_eq!(cache.build_count(), 1);
        assert!(cache.chunks(&root, 1, 0.0, 0.0, f32::NAN, 100.0).is_empty());
        assert_eq!(cache.build_count(), 2);
    }
}
