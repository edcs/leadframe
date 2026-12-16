// Ported from KiCad: none (Leadframe's wgpu renderer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Cutting a layer mesh into pieces that each fit in a GPU buffer.

use crate::tessellate::{NO_OFFSET, Offset};

/// Bytes a vertex takes in vertex buffers, at most: its position, and its offset when it has
/// one (a buffer of each, so this bounds both).
const VERTEX_BYTES: u64 = (std::mem::size_of::<[f32; 2]>() + std::mem::size_of::<Offset>()) as u64;
/// Bytes an index takes in an index buffer.
const INDEX_BYTES: u64 = std::mem::size_of::<u32>() as u64;

/// A run of a mesh's triangles with its own vertices and indices.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeshChunk {
    pub vertices: Vec<[f32; 2]>,
    /// Each vertex's stroke offset (see [`crate::tessellate::Mesh::offsets`]); empty when the
    /// mesh had none.
    pub offsets: Vec<Offset>,
    pub indices: Vec<u32>,
}

/// Whether a mesh fits in buffers of at most `max_bytes` each.
pub(crate) fn fits(vertices: usize, indices: usize, max_bytes: u64) -> bool {
    vertices as u64 * VERTEX_BYTES <= max_bytes && indices as u64 * INDEX_BYTES <= max_bytes
}

/// Cuts a mesh into chunks whose vertex and index buffers are each at most `max_bytes`, in
/// the mesh's triangle order so the draw order of overlapping triangles is kept. A limit too
/// small for one triangle is raised to hold one.
pub(crate) fn split_mesh(
    vertices: &[[f32; 2]],
    offsets: &[Offset],
    indices: &[u32],
    max_bytes: u64,
) -> Vec<MeshChunk> {
    let max_bytes = max_bytes.max(3 * VERTEX_BYTES.max(INDEX_BYTES));
    let max_vertices = (max_bytes / VERTEX_BYTES) as usize;
    let max_indices = (max_bytes / INDEX_BYTES) as usize / 3 * 3;
    let mut chunks = Vec::new();
    // Where each source vertex sits in the chunk being built.
    let mut slot = vec![u32::MAX; vertices.len()];
    let mut used: Vec<u32> = Vec::new();
    let mut current = MeshChunk {
        vertices: Vec::new(),
        offsets: Vec::new(),
        indices: Vec::new(),
    };
    for triangle in indices.as_chunks::<3>().0 {
        // A triangle that names a missing vertex draws nothing.
        if triangle.iter().any(|v| *v as usize >= vertices.len()) {
            continue;
        }
        let new = triangle
            .iter()
            .enumerate()
            .filter(|(k, v)| slot[**v as usize] == u32::MAX && !triangle[..*k].contains(v))
            .count();
        if current.indices.len() + 3 > max_indices || current.vertices.len() + new > max_vertices {
            for v in used.drain(..) {
                slot[v as usize] = u32::MAX;
            }
            chunks.push(std::mem::replace(
                &mut current,
                MeshChunk {
                    vertices: Vec::new(),
                    offsets: Vec::new(),
                    indices: Vec::new(),
                },
            ));
        }
        for &v in triangle {
            let at = &mut slot[v as usize];
            if *at == u32::MAX {
                *at = current.vertices.len() as u32;
                current.vertices.push(vertices[v as usize]);
                if !offsets.is_empty() {
                    current
                        .offsets
                        .push(offsets.get(v as usize).copied().unwrap_or(NO_OFFSET));
                }
                used.push(v);
            }
            current.indices.push(*at);
        }
    }
    if !current.indices.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each vertex's position as its offset, so a test can see that offsets travel with it.
    fn tags(v: &[[f32; 2]]) -> Vec<Offset> {
        v.iter().map(|p| [p[0] as u16, p[1] as u16]).collect()
    }

    /// A strip of `n` unit squares, two triangles each.
    fn strip(n: u32) -> (Vec<[f32; 2]>, Vec<u32>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for k in 0..n {
            let x = k as f32;
            let base = vertices.len() as u32;
            vertices.extend([[x, 0.0], [x + 1.0, 0.0], [x + 1.0, 1.0], [x, 1.0]]);
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        (vertices, indices)
    }

    #[test]
    fn a_mesh_that_fits_is_one_chunk() {
        let (v, i) = strip(3);
        assert!(fits(v.len(), i.len(), 1 << 20));
        let chunks = split_mesh(&v, &tags(&v), &i, 1 << 20);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].indices, i);
        assert_eq!(chunks[0].vertices, v);
        assert_eq!(chunks[0].offsets, tags(&v));
        // A mesh without offsets splits into chunks without them.
        assert!(split_mesh(&v, &[], &i, 1 << 20)[0].offsets.is_empty());
    }

    #[test]
    fn a_low_limit_splits_into_chunks_that_fit_and_draw_the_same_triangles() {
        let (v, i) = strip(10);
        // 20 triangles; room for 6 triangles' indices (72 bytes) and 6 vertices (72 bytes).
        let limit = 72;
        assert!(!fits(v.len(), i.len(), limit));
        let chunks = split_mesh(&v, &tags(&v), &i, limit);
        assert!(chunks.len() > 1);
        let mut drawn = Vec::new();
        for c in &chunks {
            assert!(fits(c.vertices.len(), c.indices.len(), limit));
            assert!(c.indices.iter().all(|k| (*k as usize) < c.vertices.len()));
            drawn.extend(c.indices.iter().map(|k| c.vertices[*k as usize]));
            assert_eq!(
                c.offsets,
                tags(&c.vertices),
                "offsets travel with their vertices"
            );
        }
        let want: Vec<[f32; 2]> = i.iter().map(|k| v[*k as usize]).collect();
        assert_eq!(drawn, want);
    }

    #[test]
    fn a_limit_below_one_triangle_still_draws_every_triangle() {
        let (v, i) = strip(2);
        let chunks = split_mesh(&v, &tags(&v), &i, 1);
        assert_eq!(
            chunks.iter().map(|c| c.indices.len()).sum::<usize>(),
            i.len()
        );
    }
}
