use rstar::{PointDistance, RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};

use super::document::NodeId;
use super::geometry::PdfRect;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpatialEntry {
    pub id: NodeId,
    pub page_index: u32,
    pub bbox: PdfRect,
    pub kind: String,
}

impl RTreeObject for SpatialEntry {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners([self.bbox.x0, self.bbox.y0], [self.bbox.x1, self.bbox.y1])
    }
}

impl PointDistance for SpatialEntry {
    fn distance_2(&self, point: &[f32; 2]) -> f32 {
        let dx = if point[0] < self.bbox.x0 {
            self.bbox.x0 - point[0]
        } else if point[0] > self.bbox.x1 {
            point[0] - self.bbox.x1
        } else {
            0.0
        };
        let dy = if point[1] < self.bbox.y0 {
            self.bbox.y0 - point[1]
        } else if point[1] > self.bbox.y1 {
            point[1] - self.bbox.y1
        } else {
            0.0
        };
        dx * dx + dy * dy
    }
}

/// Global R-Tree spatial index over blocks, links, figures and table cells.
#[derive(Debug, Clone, Default)]
pub struct SpatialIndex {
    tree: RTree<SpatialEntry>,
}

impl SpatialIndex {
    pub fn build(entries: Vec<SpatialEntry>) -> Self {
        Self {
            tree: RTree::bulk_load(entries),
        }
    }

    pub fn insert(&mut self, entry: SpatialEntry) {
        self.tree.insert(entry);
    }

    pub fn query_rect(&self, page_index: u32, rect: &PdfRect) -> Vec<&SpatialEntry> {
        let envelope = AABB::from_corners([rect.x0, rect.y0], [rect.x1, rect.y1]);
        self.tree
            .locate_in_envelope_intersecting(envelope)
            .filter(|e| e.page_index == page_index)
            .collect()
    }

    pub fn nearest(&self, page_index: u32, x: f32, y: f32) -> Option<&SpatialEntry> {
        self.tree
            .nearest_neighbor_iter([x, y])
            .find(|e| e.page_index == page_index)
    }

    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }
}
