#!/bin/sh
set -eu

[ "$#" -eq 0 ] || { printf 'usage: %s\n' "$0" >&2; exit 2; }
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
BIN=${ASSETWEFT_BIN:-"$ROOT/target/debug/assetweft"}
[ -x "$BIN" ] || { printf 'ASSETWEFT_BIN is not executable: %s\n' "$BIN" >&2; exit 2; }
for tool in node python3; do
    command -v "$tool" >/dev/null || { printf '%s is required\n' "$tool" >&2; exit 2; }
done

TMP=$(mktemp -d "${TMPDIR:-/tmp}/assetweft-aw035b.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
trap 'exit 1' HUP INT TERM

expect() {
    wanted_code=$1 wanted_status=$2 predicate=$3
    shift 3
    code=0
    reply=$("$BIN" --max-bytes 16777216 "$@") || code=$?
    printf '%s' "$reply" | node -e '
const [actual, expected, status, predicate, ...args] = process.argv.slice(1);
const raw = require("fs").readFileSync(0, "utf8");
const v = JSON.parse(raw);
const r = v.results;
const boundPair = () => {
    const { createHash } = require("crypto");
    const { readFileSync } = require("fs");
    const hashes = args.slice(1).map(path => createHash("sha256").update(readFileSync(path)).digest("hex"));
    return r.a.glb_sha256 === hashes[0] && r.b.glb_sha256 === hashes[1] && hashes[0] !== hashes[1];
};
const onlyViolation = (code) => boundPair() && r.violations.join(",") === code &&
    r.a.retarget_failed_stage === null && r.b.retarget_failed_stage === null;
const CHECKS = {
    retarget_pass: () => r.stages.length === 4 && r.stages.every(s => s.status === "PASS"),
    interaction_pass: () => r.visual_engine_status === "NOT_RUN",
    q6_drift_fail: () => r.attachment_results[0].world_drift_m === 0.0006 &&
        r.attachment_results[0].violation === "attachment exceeds maximum drift",
    cloth_pass: () => r.garments.length === 2 && r.visual_engine_status === "NOT_RUN",
    vfx_pass: () => r.flipbook_facts.transparent_pixel_count === 1 && r.visual_engine_status === "NOT_RUN",
    action_pass: () => r.engine_playback_status === "NOT_RUN",
    action_cleanup_fail: () => v.errors.some(e => e.code === "UncleanCancelCleanup"),
    audio_pass: () => r.bgm_status === "NOT_RUN" && !r.bgm_generated && r.provenance_entries.length === 2,
    audio_license_fail: () => r.violations.includes("CopyleftInProcessViolation"),
    engine_pass: () => r.engine_editor_runtime_status === "NOT_RUN" && !r.headless_import_is_render_pass,
    engine_texture_fail: () => v.errors.some(e => e.code === "DataTextureSrgbViolation"),
    q6_pass: () => r.attachment_results[0].world_drift_m === 0.0005 && r.attachment_results[0].lock_mode === "BYTE" &&
        r.attachment_results[0].rotation_error_deg === 0.05 && r.attachment_results[0].max_rotation_error_deg === 0.1,
    q6_rot_fail: () => r.attachment_results[0].world_drift_m === 0.0005 &&
        r.attachment_results[0].rotation_error_deg === 0.25 &&
        r.attachment_results[0].violation === "attachment exceeds maximum rotation error",
    q6_encoding_pass: () => boundPair() && r.mesh_equal && r.material_equal &&
        r.slip_delta_nm === 0 && r.a.attachment_world_m.flat().join() === r.b.attachment_world_m.flat().join(),
    q6_ab_pass: () => boundPair() && r.mesh_equal && r.material_equal && r.slip_delta_nm === -1000000 &&
        r.a.max_contact_slip_nm === 5000000 && r.b.max_contact_slip_nm === 4000000 &&
        r.world_drift_m.join() === "0,0,0.0005,0,0" && r.rotation_error_deg === 0.05 &&
        r.clip_name === "Q6_Calibration" && r.sample_times_s.join() === "0,0.25,0.5,0.75,1" &&
        r.foot_marker === "foot" && r.stance_frames.join() === "0,2",
    q6_mesh_fail: () => onlyViolation("MeshChanged") && !r.mesh_equal && r.material_equal,
    q6_topology_fail: () => onlyViolation("MeshChanged") && !r.mesh_equal && r.material_equal,
    q6_material_fail: () => onlyViolation("MaterialChanged") && r.mesh_equal && !r.material_equal,
    q6_slip_fail: () => onlyViolation("FootSlipWorsened") && r.mesh_equal && r.material_equal &&
        r.b.max_contact_slip_nm === 6000000 && r.slip_delta_nm === 1000000 &&
        r.b.max_contact_slip_m < 0.01,
    q6_world_fail: () => onlyViolation("WorldDriftExceeded") && r.world_drift_m[2] === 0.0006 &&
        r.b.attachment.world_drift_m === 0,
    q6_rotation_fail: () => onlyViolation("RotationExceeded") && r.rotation_error_deg === 0.15 &&
        r.a.attachment.status === "PASS" && r.b.attachment.status === "PASS",
    q6_clock_fail: () => r === null && v.errors[0].message.includes("sample times differ"),
    q6_clip_fail: () => r === null && v.errors[0].message.includes("another clip targets"),
    q6_unsupported: () => r === null && v.errors[0].message.includes("unsupported fields"),
};
if (raw.includes("\n") || actual !== expected || v.schema_version !== 1 || v.status !== status ||
    !Array.isArray(v.errors) || !Object.hasOwn(CHECKS, predicate) || !CHECKS[predicate]()) {
    console.error(JSON.stringify({expected, status, predicate, actual, receipt: v}));
    process.exit(1);
}
if (predicate === "q6_ab_pass") {
    process.stdout.write(JSON.stringify({
        profile: r.profile, clip_name: r.clip_name, sample_times_s: r.sample_times_s,
        foot_marker: r.foot_marker, stance_frames: r.stance_frames,
        a_sha256: r.a.glb_sha256, b_sha256: r.b.glb_sha256,
        mesh_sha256: r.a.mesh_sha256, material_sha256: r.a.material_sha256,
        a_slip_nm: r.a.max_contact_slip_nm, b_slip_nm: r.b.max_contact_slip_nm,
        world_drift_m: r.world_drift_m, rotation_error_deg: r.rotation_error_deg
    }));
}
' "$code" "$wanted_code" "$wanted_status" "$predicate" "$@"
}

RIG=$ROOT/examples/rigged-simple/RiggedSimple.glb
python3 - "$TMP" "$RIG" <<'PY'
import copy
import hashlib
import json
import math
from pathlib import Path
import struct
import sys
import wave
import zlib

tmp, rig = map(Path, sys.argv[1:])

def spec(name, value):
    (tmp / (name + ".json")).write_text(json.dumps(value), encoding="utf-8")

def glb(name, doc, chunks):
    data = json.dumps(doc).encode()
    data += b" " * (-len(data) % 4)
    (tmp / (name + ".glb")).write_bytes(
        struct.pack("<4sIII4s", b"glTF", 2, 20 + len(data) + len(chunks), len(data), b"JSON")
        + data + chunks
    )

raw = rig.read_bytes()
end = 20 + struct.unpack_from("<I", raw, 12)[0]
doc, chunks = json.loads(raw[20:end]), raw[end:]
attributes = doc["meshes"][0]["primitives"][0]["attributes"]
mesh = {"primitives": [{"attributes": {"POSITION": attributes["POSITION"]}}]}
doc["meshes"].append(mesh)
doc["nodes"][2]["name"] = "tunic"
body = len(doc["nodes"])
doc["nodes"].extend([{"name": "body", "mesh": 1}, {"name": "buckle", "mesh": 1},
                     {"name": "socket", "children": [body + 3]},
                     {"name": "part", "mesh": 1, "translation": [0.0005, 0, 0]}])
doc["scenes"][0]["nodes"].extend([body, body + 1, body + 2])
part = doc["nodes"][body + 3]

def rotation_z(degrees):
    half = math.radians(degrees) / 2
    return [0, 0, math.sin(half), math.cos(half)]

part["rotation"] = rotation_z(0.05)
glb("bundle", doc, chunks)
part["rotation"] = rotation_z(0.25)
glb("over-rotation", doc, chunks)
part["rotation"] = rotation_z(0.05)
doc["nodes"][body + 3]["translation"][0] = 0.0006
glb("over-drift", doc, chunks)
spec("face", {"face_mode": "not-applicable", "expected_expressions": [],
              "rigid_attachments": [{"socket_node": "socket", "attachment_node": "part",
                                     "expected_offset_m": [0, 0, 0],
                                     "max_drift_m": 0.0005, "max_rotation_error_deg": 0.1,
                                     "lock_mode": "BYTE"}]})

# Read both output meshes back. Bind the attachment primitive, accessor and
# referenced buffer bytes, excluding the intentionally varied node transform.
def attachment_sha(path):
    raw = path.read_bytes()
    end = 20 + struct.unpack_from("<I", raw, 12)[0]
    doc = json.loads(raw[20:end])
    node = next(node for node in doc["nodes"] if node.get("name") == "part")
    mesh = doc["meshes"][node["mesh"]]
    accessor = doc["accessors"][mesh["primitives"][0]["attributes"]["POSITION"]]
    view = doc["bufferViews"][accessor["bufferView"]]
    start = end + 8 + view.get("byteOffset", 0)
    metadata = json.dumps([mesh, accessor, view], sort_keys=True).encode()
    return hashlib.sha256(metadata + raw[start:start + view["byteLength"]]).hexdigest()

before = attachment_sha(tmp / "bundle.glb")
for variant in ("over-drift.glb", "over-rotation.glb"):
    if before != attachment_sha(tmp / variant):
        raise SystemExit("locked attachment mesh changed")
(tmp / "mesh.sha256").write_text(before, encoding="ascii")

def q6(name, *, encoded=False, slip=0.005, socket_shift=0, degrees=0,
       vertex=0, topology=False, metal=None, times=(0, .25, .5, .75, 1),
       clip_name="Q6_Calibration", unsupported=False):
    fixture = copy.deepcopy(doc)
    data = bytearray(chunks[8:])

    def accessor(rows, fmt, component, kind):
        data.extend(b"\0" * (-len(data) % 4))
        start = len(data)
        for row in rows:
            data.extend(struct.pack("<" + fmt, *row))
        view = len(fixture["bufferViews"])
        fixture["bufferViews"].append(
            {"buffer": 0, "byteOffset": start, "byteLength": len(data) - start})
        index = len(fixture["accessors"])
        fixture["accessors"].append(
            {"bufferView": view, "componentType": component, "count": len(rows), "type": kind,
             "min": list(map(min, zip(*rows))), "max": list(map(max, zip(*rows)))})
        return index

    positions = accessor([(-0.0 if encoded else 0.0, 0, 0), (0.1 + vertex, 0, 0), (0, 0.1, 0)],
                         "3f", 5126, "VEC3")
    order = [0, 2, 1] if topology else [0, 1, 2]
    indices = accessor([[i] for i in order], "I" if encoded else "H",
                       5125 if encoded else 5123, "SCALAR")
    colors = {"baseColorFactor": [1, 1, 1, 1], "roughnessFactor": 1, "metallicFactor": 1} if encoded else {}
    if metal is not None:
        colors["metallicFactor"] = metal
    material = {"pbrMetallicRoughness": colors, "emissiveFactor": [0, 0, 0],
                "doubleSided": False, "alphaMode": "OPAQUE"} if encoded else {"pbrMetallicRoughness": colors}
    if unsupported:
        material["extras"] = {"unsupported": True}
    material_index = len(fixture["materials"])
    fixture["materials"].append(material)
    part_node = fixture["nodes"][body + 3]
    part_node.update(mesh=len(fixture["meshes"]), translation=[0, 0, 0], rotation=rotation_z(degrees))
    fixture["meshes"].append({"primitives": [
        {"attributes": {"POSITION": positions}, "indices": indices, "material": material_index}]})
    if encoded:
        fixture["meshes"][-1]["primitives"][0]["mode"] = 4
    foot = len(fixture["nodes"])
    fixture["nodes"].append({"name": "foot"})
    fixture["scenes"][0]["nodes"].append(foot)
    clock = accessor([[t] for t in times], "f", 5126, "SCALAR")
    sockets = accessor([(0, 0, 0), (0, 0, 0.01), (socket_shift, 0, 0.02),
                        (0, 0, 0.03), (0, 0, 0)], "3f", 5126, "VEC3")
    feet = accessor([(0, 0, 0), (slip / 2, 0, 0), (0, 0, slip),
                     (0, 0.08, 0), (0, 0, 0)], "3f", 5126, "VEC3")
    fixture["animations"].append({"name": clip_name, "channels": [
        {"sampler": i, "target": {"node": index, "path": "translation"}}
        for i, index in enumerate([body + 2, foot])],
        "samplers": [{"input": clock, "output": i} for i in [sockets, feet]]})
    fixture["buffers"][0]["byteLength"] = len(data)
    data.extend(b"\0" * (-len(data) % 4))
    glb(name, fixture, struct.pack("<I4s", len(data), b"BIN\0") + data)

q6("q6-a")
q6("q6-encoding", encoded=True)
q6("q6-b", encoded=True, slip=0.004, socket_shift=0.0005, degrees=0.05)
q6("q6-mesh", encoded=True, vertex=0.001)
q6("q6-topology", encoded=True, topology=True)
q6("q6-material", encoded=True, metal=0.8)
q6("q6-slip", encoded=True, slip=0.006)
q6("q6-world", encoded=True, socket_shift=0.0006)
q6("q6-rot-a", degrees=-0.075)
q6("q6-rot-b", encoded=True, degrees=0.075)
q6("q6-clock", times=(0, .25, .51, .75, 1))
q6("q6-clip", clip_name="Different_Clip")
q6("q6-unsupported", encoded=True, unsupported=True)

def rig_spec(height, upper, lower):
    return {"height_m": height, "limbs": [{"name": "foot", "upper_len_m": upper,
            "lower_len_m": lower, "max_extension_ratio": 0.9}]}

def frame(x, height, contact):
    return {"root_pos": [0, 0, 0], "targets": [{"limb": "foot", "hip_pos": [x, 0.5, 0],
            "end_effector_pos": [x, height, 0], "foot_contact_pos": contact}]}

for name, swing in (("idle", 0), ("attack", 0.03), ("skill", 0.08),
                    ("hit_react", 0.04), ("death", 0.12)):
    spec(name, {"source_rig": rig_spec(1.75, 0.5, 0.4), "target_rig": rig_spec(1.4, 0.4, 0.35),
                "contact": {"foot_marker": "foot", "stance_frames": [0, 1],
                            "max_slip_m": 0.01, "loop_tolerance_m": 0.02},
                "frames": [frame(0, 0, [0, 0, 0]), frame(0.005, 0, [0.005, 0, 0]),
                           frame(0.01, swing, None), frame(0, 0, None)]})

def actor(name, root, anchor):
    return {"actor_id": name, "timestamps_ms": list(range(0, 320, 40)),
            "root_positions_m": [[root, 0, 0]] * 8,
            "anchor_positions_m": [[anchor if 2 <= i <= 4 else root, 0, 0] for i in range(8)]}

spec("interaction", {"scope": "shared_clock_kinematic",
     "actors": [actor("attacker", 0, 0), actor("defender", 1, 0.02)],
     "interaction": {"actor_a": "attacker", "actor_b": "defender", "contact_window_frames": [2, 4],
                     "separation_window_frames": [5, 7], "max_contact_distance_m": 0.03,
                     "min_separation_distance_m": 0.5, "forbidden_interpenetration_m": 0.01}})

spec("cloth", {"garments": [
    {"node_name": node, "binding_kind": binding, "body_mesh_node": "body",
     "max_weight_sum_error": 0.0001, "max_stretch_ratio": 0.1, "max_penetration_m": 0.05,
     "require_supported_structure": True} for node, binding in (("tunic", "skinned"), ("buckle", "rigid"))],
    "sampled_motion_poses": [{"frame": i, "body_vertices": [[0, 0, 0], [1, 1, 1]],
      "garment_vertices": [[0, 0, 1.5], [1, 0, 1.5]], "rest_garment_edges": [[0, 1]],
      "reference_edge_lengths_m": [1]} for i in (1, 2)]})

def png_chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

(tmp / "atlas.png").write_bytes(b"\x89PNG\r\n\x1a\n"
    + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 6, 0, 0, 0))
    + png_chunk(b"IDAT", zlib.compress(bytes([0, 1, 2, 3, 0, 1, 2, 3, 255])))
    + png_chunk(b"IEND", b""))
spec("vfx", {"vfx_mode": "flipbook", "authoring_state": "native_editable",
     "requires_native_editable": True, "timing": {"fps": 20, "frame_count": 2, "duration_ms": 100,
     "loop_cycle": True, "blend_mode": "alpha"}, "parameters": [{"name": "intensity", "value": 0.5,
     "min": 0, "max": 1}], "flipbook": {"frame_width": 1, "frame_height": 1, "columns": 2,
     "rows": 1, "require_transparency": True}})

action = {"clip_duration_ms": 300,
          "phases": {"charge_ms": [0, 100], "release_ms": [100, 200], "recovery_ms": [200, 300]},
          "bindings": [
              {"id": "glow", "kind": "vfx", "phase": "charge", "trigger_ms": 0, "duration_ms": 100,
               "cancel_cleanup_policy": "stop_and_clear", "event_source": "fixed_timeline",
               "claims_gameplay_hit": False},
              {"id": "impact", "kind": "sfx", "phase": "release", "trigger_ms": 150, "duration_ms": 30,
               "cancel_cleanup_policy": "stop_and_clear", "event_source": "authoritative_hit",
               "claims_gameplay_hit": True},
              {"id": "tail", "kind": "sfx", "phase": "recovery", "trigger_ms": 200, "duration_ms": 100,
               "cancel_cleanup_policy": "fade_out", "event_source": "fixed_timeline",
               "claims_gameplay_hit": False}]}
spec("action", action)
action["bindings"][0]["cancel_cleanup_policy"] = "persist_leak"
spec("action-leak", action)

for name, samples in (("voice", (0, 4096, -4096, 0)), ("impact", (0, 8192, -8192, 0))):
    with wave.open(str(tmp / (name + ".wav")), "wb") as wav:
        wav.setparams((1, 2, 4, 0, "NONE", "not compressed"))
        wav.writeframes(struct.pack("<4h", *samples))
track = {"track_id": "voice", "model_id": "tts-fixture", "wav_path": "voice.wav",
         "expected_channels": 1, "expected_sample_rate_hz": 4,
         "min_duration_ms": 1000, "max_duration_ms": 1000,
         "licensing": {"code_license": "GPL-3.0", "weights_license": "MIT",
                       "dataset_license": "CC0-1.0", "service_tos_ref": "offline",
                       "linkage": "external_subprocess", "dependency_name": "piper1-gpl"}}
voice = copy.deepcopy(track)
voice.update(text_version="v1", script_text="Ready!", voice_id="voice-fixture",
             external_runtime_status="NOT_RUN")
sfx = dict(track, track_id="impact", model_id="sfx-fixture", wav_path="impact.wav",
           category="impact", loop_region={"start_sample": 0, "end_sample": 4,
           "max_step_delta": 0.125, "max_zero_crossing_offset": 0})
audio = {"voice": voice, "sfx": [sfx], "bgm": None}
spec("audio", audio)
voice["licensing"]["linkage"] = "in_process"
spec("audio-gpl", audio)

source = [0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 4, 5, 6, 1]
for engine, adapter, units, position, ibm in (
    ("unity", "unity_csharp", "m", [-1, 2, 3], [0, -1, 0, 0, 0, 0, 1, 0, -1, 0, 0, 0, -4, 5, 6, 1]),
    ("unreal", "unreal_python", "cm", [100, 300, 200], [0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 400, 600, 500, 1]),
    ("godot", "godot_gdscript", "m", [1, 2, 3], source),
):
    left_handed = engine != "godot"
    packed = ({"map_role": "metallic_smoothness", "srgb": False, "channel_order": "R=metallic,A=smoothness",
               "smoothness_inverted_from_roughness": True} if engine == "unity" else
              {"map_role": "orm", "srgb": False, "channel_order": "RGB=ORM"})
    check = {"target_engine": engine, "asset_category": "rigged_action", "engine_version": "1.2.3",
             "plugin_version": "0.1.0", "adapter_kind": adapter, "adapter_entrypoint": "Import",
             "scale_units": units, "dependencies": [],
             "transform_sample": {"source_position_m": [1, 2, 3], "target_position": position,
                "source_triangle": [2, 3, 4], "target_triangle": [2, 4, 3] if left_handed else [2, 3, 4],
                "source_tangent_w": 1, "target_tangent_w": -1 if left_handed else 1,
                "source_ibm_col_major": source, "target_ibm_col_major": ibm, "max_tolerance": 0},
             "pbr_textures": [packed, {"map_role": "normal", "srgb": False}]}
    spec(engine, check)
    if engine == "unity":
        check["pbr_textures"][1]["srgb"] = True
        spec("engine-srgb", check)
PY

for clip in idle attack skill hit_react death; do
    expect 0 PASS retarget_pass \
        motion-retarget "$TMP/$clip.json"
done
expect 0 PASS interaction_pass motion-interaction "$TMP/interaction.json"
expect 0 PASS q6_pass \
    face-attachment-inspect "$TMP/bundle.glb" --spec "$TMP/face.json"
expect 1 FAIL q6_drift_fail \
    face-attachment-inspect "$TMP/over-drift.glb" --spec "$TMP/face.json"
expect 1 FAIL q6_rot_fail \
    face-attachment-inspect "$TMP/over-rotation.glb" --spec "$TMP/face.json"
expect 0 PASS q6_encoding_pass q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-encoding.glb"
calibration=$(expect 0 PASS q6_ab_pass q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-b.glb")
expect 1 FAIL q6_mesh_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-mesh.glb"
expect 1 FAIL q6_topology_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-topology.glb"
expect 1 FAIL q6_material_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-material.glb"
expect 1 FAIL q6_slip_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-slip.glb"
expect 1 FAIL q6_world_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-world.glb"
expect 1 FAIL q6_rotation_fail q6-calibrate "$TMP/q6-rot-a.glb" "$TMP/q6-rot-b.glb"
expect 2 INVALID_INPUT q6_clock_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-clock.glb"
expect 2 INVALID_INPUT q6_clip_fail q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-clip.glb"
expect 2 INVALID_INPUT q6_unsupported q6-calibrate "$TMP/q6-a.glb" "$TMP/q6-unsupported.glb"
expect 0 PASS cloth_pass \
    cloth-inspect "$TMP/bundle.glb" --spec "$TMP/cloth.json"
expect 0 PASS vfx_pass \
    vfx-inspect "$TMP/vfx.json" --flipbook "$TMP/atlas.png"
expect 0 PASS action_pass action-presentation-inspect "$TMP/action.json"
expect 1 FAIL action_cleanup_fail \
    action-presentation-inspect "$TMP/action-leak.json"
expect 0 PASS audio_pass \
    audio-connector-inspect "$TMP/audio.json"
expect 1 FAIL audio_license_fail audio-connector-inspect "$TMP/audio-gpl.json"
for engine in unity unreal godot; do
    expect 0 PASS engine_pass \
        engine-contract-check "$TMP/$engine.json"
done
expect 1 FAIL engine_texture_fail \
    engine-contract-check "$TMP/engine-srgb.json"

printf '{"status":"PASS","checks":{"combat_clips":5,"interactions":1,"rigid_attachments":1,"garments":2,"vfx":1,"action_presentations":1,"audio_tracks":2,"engine_contracts":3,"negative_controls":5},"q6":{"max_drift_m":0.0005,"pass_world_drift_m":0.0005,"rejected_world_drift_m":0.0006,"max_rotation_error_deg":0.1,"pass_rotation_error_deg":0.05,"rejected_rotation_error_deg":0.25,"locked_mesh_sha256":"%s"},"q6_calibration_ab":%s,"not_run":{"live_unity_editor_render":"NOT_RUN","live_unreal_editor_render":"NOT_RUN","live_godot_editor_render":"NOT_RUN","independent_ta_review_status":"NOT_RUN","optional_bgm_generation":"NOT_RUN","asr_tts_playback":"NOT_RUN"}}\n' "$(cat "$TMP/mesh.sha256")" "$calibration"
