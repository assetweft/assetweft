use super::{AttachmentResult, face_attachment_domain::distance, quantize_1e6};
use serde::Serialize;

pub(super) const CLIP: &str = "Q6_Calibration";
pub(super) const TIMES: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
pub(super) const FOOT: &str = "foot";
pub(super) const STANCE: [usize; 2] = [0, 2];
pub(super) const MAX_DRIFT_M: f64 = 0.0005;
pub(super) const MAX_ROTATION_DEG: f64 = 0.1;

#[derive(Serialize)]
pub(super) struct Side {
    pub glb_sha256: String,
    pub mesh_sha256: String,
    pub material_sha256: String,
    pub foot_world_m: [[f64; 3]; 5],
    pub socket_world_m: [[f64; 3]; 5],
    pub attachment_world_m: [[f64; 3]; 5],
    pub attachment: AttachmentResult,
    pub retarget_failed_stage: Option<&'static str>,
    pub max_contact_slip_m: Option<f64>,
    pub max_contact_slip_nm: Option<f64>,
}

#[derive(Serialize)]
pub struct Q6Report {
    profile: &'static str,
    clip_name: &'static str,
    sample_times_s: [f32; 5],
    foot_marker: &'static str,
    stance_frames: [usize; 2],
    a: Side,
    b: Side,
    mesh_equal: bool,
    material_equal: bool,
    world_drift_m: [f64; 5],
    rotation_error_deg: f64,
    slip_delta_nm: Option<f64>,
    pub violations: Vec<&'static str>,
    visual_engine_status: &'static str,
}

pub(super) fn compare(a: Side, b: Side, rotation_error_deg: f64) -> Result<Q6Report, String> {
    let mesh_equal = a.mesh_sha256 == b.mesh_sha256;
    let material_equal = a.material_sha256 == b.material_sha256;
    let mut world_drift_m = [0.0; 5];
    for (index, drift) in world_drift_m.iter_mut().enumerate() {
        *drift = quantize_1e6(distance(
            a.attachment_world_m[index],
            b.attachment_world_m[index],
        ))
        .map_err(|e| e.to_string())?;
    }
    let retarget_pass = a.retarget_failed_stage.is_none() && b.retarget_failed_stage.is_none();
    let slip_delta_nm = a
        .max_contact_slip_nm
        .zip(b.max_contact_slip_nm)
        .filter(|_| retarget_pass)
        .map(|(a, b)| b - a);
    let violations = [
        (!mesh_equal, "MeshChanged"),
        (!material_equal, "MaterialChanged"),
        (a.attachment.violation.is_some(), "BaselineAttachmentFailed"),
        (
            b.attachment.violation.is_some(),
            "CandidateAttachmentFailed",
        ),
        (
            world_drift_m.iter().any(|&drift| drift > MAX_DRIFT_M),
            "WorldDriftExceeded",
        ),
        (rotation_error_deg > MAX_ROTATION_DEG, "RotationExceeded"),
        (!retarget_pass || slip_delta_nm.is_none(), "RetargetFailed"),
        (
            slip_delta_nm.is_some_and(|delta| delta > 0.0),
            "FootSlipWorsened",
        ),
    ]
    .into_iter()
    .filter_map(|(failed, code)| failed.then_some(code))
    .collect();
    Ok(Q6Report {
        profile: "Q6_FIXED_RIGID_ATTACHMENT_V1",
        clip_name: CLIP,
        sample_times_s: TIMES,
        foot_marker: FOOT,
        stance_frames: STANCE,
        a,
        b,
        mesh_equal,
        material_equal,
        world_drift_m,
        rotation_error_deg,
        slip_delta_nm,
        violations,
        visual_engine_status: "NOT_RUN",
    })
}
