use crate::production::local_retime_application::{SPLIT, Sweep};
use gltf::{
    accessor, buffer,
    json::{self, validation::Checked},
};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::ops::Range;

const BASE_END: f32 = 1.5;
const RETIMED_END: f32 = 2.375;

#[derive(Deserialize)]
struct Document<'a> {
    #[serde(borrow)]
    accessors: Vec<Bounds<'a>>,
    animations: Vec<Clip>,
}

#[derive(Deserialize)]
struct Bounds<'a> {
    #[serde(borrow)]
    min: Option<&'a RawValue>,
    #[serde(borrow)]
    max: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Clip {
    name: String,
}

pub(crate) fn inspect(bytes: &[u8], edited: bool) -> Result<Sweep, &'static str> {
    let (gltf, _) = crate::assurance::gltf_checks::parse_glb(bytes)
        .map_err(|_| "local retime GLB structure")?;
    let glb = gltf::binary::Glb::from_slice(bytes).map_err(|_| "local retime container")?;
    let bin = glb.bin.as_deref().ok_or("local retime BIN")?;
    let mut buffers = gltf.buffers();
    let buffer = buffers.next().ok_or("local retime buffer")?;
    let json: Value = serde_json::from_slice(&glb.json).map_err(|_| "local retime JSON")?;
    if buffers.next().is_some()
        || !matches!(buffer.source(), buffer::Source::Bin)
        || buffer.length() != bin.len()
        || bytes.len() != 28 + glb.json.len() + bin.len()
        || has_extension(&json)
        || gltf.accessors().any(|a| a.sparse().is_some())
        || gltf.images().next().is_some()
    {
        return Err("unsupported local retime buffer or extension");
    }
    let doc: Document<'_> =
        serde_json::from_slice(&glb.json).map_err(|_| "local retime animation JSON")?;
    let clip_index = |name| doc.animations.iter().position(|clip| clip.name == name);
    let (Some(idle), Some(sweep)) = (clip_index("Idle_Loop"), clip_index("InPlace_Sweep")) else {
        return Err("expected Idle_Loop and InPlace_Sweep");
    };
    if doc.animations.len() != 2 {
        return Err("expected exactly two local retime clips");
    }
    let root = gltf.as_json();
    let time_index =
        clip_clock(root, &root.animations[sweep]).ok_or("unsupported sweep clocks or channels")?;
    let idle_index =
        clip_clock(root, &root.animations[idle]).ok_or("unsupported idle clocks or channels")?;
    let accessor = |i| gltf.accessors().nth(i).ok_or("local retime accessor");
    let time = accessor(time_index)?;
    let view = time.view().ok_or("missing sweep time view")?;
    if idle_index == time_index
        || gltf
            .animations()
            .flat_map(|a| a.samplers())
            .any(|s| s.output().index() == time_index)
        || gltf.skins().any(|s| {
            s.inverse_bind_matrices()
                .is_some_and(|a| a.index() == time_index)
        })
        || gltf.meshes().flat_map(|m| m.primitives()).any(|p| {
            p.indices().is_some_and(|a| a.index() == time_index)
                || p.attributes().any(|(_, a)| a.index() == time_index)
                || p.morph_targets().any(|target| {
                    [target.positions(), target.normals(), target.tangents()]
                        .into_iter()
                        .flatten()
                        .any(|a| a.index() == time_index)
                })
        })
        || gltf
            .accessors()
            .any(|a| a.index() != time_index && a.view().is_some_and(|v| v.index() == view.index()))
    {
        return Err("shared sweep time accessor or buffer view");
    }
    let end = if edited { RETIMED_END } else { BASE_END };
    let (span, times) = timeline(&time, bin, &doc.accessors[time_index], end)?;
    timeline(&accessor(idle_index)?, bin, &doc.accessors[idle_index], 4.0)?;
    if !times.contains(&SPLIT) {
        return Err("missing recovery split");
    }
    for other in gltf.views().filter(|v| v.index() != view.index()) {
        let other_end = other
            .offset()
            .checked_add(other.length())
            .ok_or("invalid GLB view span")?;
        if other_end > bin.len() || (other.offset() < span.end && other_end > span.start) {
            return Err("overlapping sweep view or invalid GLB view span");
        }
    }

    let max = doc.accessors[time_index]
        .max
        .ok_or("missing sweep max")?
        .get()
        .as_bytes();
    let max_start = max.as_ptr() as usize - glb.json.as_ptr() as usize;
    let json = glb.json.trim_ascii_end();
    // Keep all other JSON literals intact, including precision beyond f64.
    let locked_json = [&json[..max_start], b"null", &json[max_start + max.len()..]].concat();
    Ok(Sweep {
        locked_json,
        locked_bin: [&bin[..span.start], &bin[span.end..]].concat(),
        times,
    })
}

fn has_extension(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            matches!(
                name.as_str(),
                "extensions" | "extensionsUsed" | "extensionsRequired"
            ) || has_extension(value)
        }),
        Value::Array(items) => items.iter().any(has_extension),
        _ => false,
    }
}

fn timeline(
    accessor: &gltf::Accessor<'_>,
    bin: &[u8],
    bounds: &Bounds<'_>,
    end: f32,
) -> Result<(Range<usize>, Vec<f32>), &'static str> {
    let view = accessor.view().ok_or("missing time view")?;
    if accessor.data_type() != accessor::DataType::F32
        || accessor.dimensions() != accessor::Dimensions::Scalar
        || accessor.normalized()
        || accessor.offset() != 0
        || view.target().is_some()
        || view.stride().is_some()
        || !view.offset().is_multiple_of(4)
        || accessor.count().checked_mul(4) != Some(view.length())
    {
        return Err("expected a dedicated packed FLOAT SCALAR timeline");
    }
    let limit = view
        .offset()
        .checked_add(view.length())
        .ok_or("time view overflow")?;
    let span = view.offset()..limit;
    let times = bin
        .get(span.clone())
        .ok_or("out-of-bounds time view")?
        .chunks_exact(4)
        .map(|v| f32::from_le_bytes(v.try_into().expect("four bytes")))
        .collect::<Vec<_>>();
    let read_bound = |field: Option<&RawValue>| serde_json::from_str::<[f64; 1]>(field?.get()).ok();
    if times.first().map(|t| t.to_bits()) != Some(0)
        || times.last() != Some(&end)
        || !times.iter().all(|t| t.is_finite())
        || !times.windows(2).all(|pair| pair[0] < pair[1])
        || read_bound(bounds.min) != Some([0.0])
        || read_bound(bounds.max) != Some([f64::from(end)])
    {
        return Err("invalid local retime timeline samples or bounds");
    }
    Ok((span, times))
}

fn clip_clock(root: &json::Root, clip: &json::Animation) -> Option<usize> {
    use json::{
        accessor::Type,
        animation::{Interpolation, Property},
    };
    let clock = clip.samplers.first()?.input;
    let count = root.get(clock)?.count;
    let mut used = vec![false; clip.samplers.len()];
    for channel in &clip.channels {
        root.get(channel.target.node)?;
        let kind = match channel.target.path {
            Checked::Valid(Property::Translation | Property::Scale) => Type::Vec3,
            Checked::Valid(Property::Rotation) => Type::Vec4,
            _ => return None,
        };
        let index = channel.sampler.value();
        let sampler = clip.samplers.get(index)?;
        let output = root.get(sampler.output)?;
        if sampler.input != clock
            || sampler.interpolation != Checked::Valid(Interpolation::Linear)
            || output.count != count
            || output.type_ != Checked::Valid(kind)
            || !matches!(
                output.component_type,
                Checked::Valid(json::accessor::GenericComponentType(
                    json::accessor::ComponentType::F32,
                ))
            )
        {
            return None;
        }
        used[index] = true;
    }
    used.into_iter().all(|used| used).then_some(clock.value())
}
