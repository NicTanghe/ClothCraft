use super::AvatarSizing;
use crate::avatar::SurfaceMesh;
use glam::DVec3;
use openusd::sdf::{Data, Path, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path as FilePath;

pub(crate) fn load_source(path: &FilePath) -> Result<SurfaceMesh, String> {
    if !crate::document::is_usd_path(path) {
        return SurfaceMesh::load_obj(path);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("Cannot read avatar {}: {error}", path.display()))?;
    let data = Data::from_specs(
        openusd::usda::parser::Parser::new(&text)
            .parse()
            .map_err(|error| format!("Cannot parse avatar USDA: {error}"))?,
    );
    let read = |property| {
        let path = Path::new(property).map_err(|e| e.to_string())?;
        data.spec(&path)
            .and_then(|spec| spec.get("default"))
            .ok_or_else(|| format!("Missing avatar property {property}"))
    };
    let Value::Vec3dVec(vertices) = read("/Avatar/Body.clothcraft:sourcePoints")? else {
        return Err("Invalid USD source avatar positions".into());
    };
    let Value::IntVec(indices) = read("/Avatar/Body.faceVertexIndices")? else {
        return Err("Invalid USD source avatar indices".into());
    };
    let (triangles, extra) = indices.as_chunks::<3>();
    if !extra.is_empty() || indices.iter().any(|&i| i < 0) {
        return Err("Invalid USD source avatar triangles".into());
    }
    let mesh = SurfaceMesh {
        vertices: vertices.iter().map(|p| DVec3::new(p.x, p.y, p.z)).collect(),
        triangles: triangles.iter().map(|t| t.map(|i| i as usize)).collect(),
    };
    mesh.validate()?;
    Ok(mesh)
}

/// The reference exposes standard USD mesh data and exact source positions for
/// reopening the editor. The main layer overrides the mesh's visible points.
pub(crate) fn source_layer(mesh: &SurfaceMesh, sizing: &AvatarSizing) -> String {
    let mut out = String::from(
        "#usda 1.0\n(\n    defaultPrim = \"Avatar\"\n    metersPerUnit = 1\n    upAxis = \"Y\"\n)\n\ndef Xform \"Avatar\"\n{\n    def Mesh \"Body\"\n    {\n        uniform token subdivisionScheme = \"none\"\n        point3f[] points = [",
    );
    write_points(&mut out, &mesh.vertices);
    out.push_str("]\n        custom double3[] clothcraft:sourcePoints = [");
    write_points(&mut out, &mesh.vertices);
    out.push_str("]\n        int[] faceVertexCounts = [");
    for i in 0..mesh.triangles.len() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('3');
    }
    out.push_str("]\n        int[] faceVertexIndices = [");
    for (i, index) in mesh.triangles.iter().flatten().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write!(out, "{index}").unwrap();
    }
    out.push_str("]\n    }\n");
    write_anchors(&mut out, &sizing.anchors);
    out.push_str("}\n");
    out
}

fn write_points(out: &mut String, points: &[DVec3]) {
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write!(out, "({}, {}, {})", p.x, p.y, p.z).unwrap();
    }
}

fn write_anchors(out: &mut String, anchors: &BTreeMap<String, DVec3>) {
    out.push_str("    custom string[] clothcraft:anchorIds = [");
    for (i, id) in anchors.keys().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write!(out, "\"{id}\"").unwrap();
    }
    out.push_str("]\n    custom double3[] clothcraft:anchorPositions = [");
    write_points(out, &anchors.values().copied().collect::<Vec<_>>());
    out.push_str("]\n");
}
