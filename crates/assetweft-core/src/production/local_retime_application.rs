use super::{
    domain::{AcceptanceReport, Candidate, ComponentEvidence, ComponentSnapshot},
    ports::AcceptanceError,
};
use crate::catalog::domain::{AssetVersion, FixtureContract};

pub const STRUCTURE: &str = "LOCAL_MOTION_RETIME_STRUCTURE_V1";
pub(crate) const SOURCE: &str = "LOCAL_PROJECT_EDIT";
pub(crate) const SPLIT: f32 = 0.625;

pub(crate) fn check_contract(contract: &FixtureContract) -> Result<(), AcceptanceError> {
    if contract.contract_id != STRUCTURE
        || contract.max_component_bytes != super::rigged_simple::BYTE_LIMIT
        || !contract.required_quality.is_empty()
    {
        return Err(AcceptanceError::InvalidInput(
            "local retime requires fixed byte limit and no quality claim",
        ));
    }
    Ok(())
}

pub(crate) struct Sweep {
    pub locked_json: Vec<u8>,
    pub locked_bin: Vec<u8>,
    pub times: Vec<f32>,
}

pub(crate) trait LoadOwner {
    fn load_local_retime_owner(
        &mut self,
        version: &str,
        edited: bool,
    ) -> Result<Checked, AcceptanceError>;
}

pub(crate) struct Checked {
    pub metadata: AssetVersion,
    pub sweep: Sweep,
    pub(crate) structure: ComponentEvidence,
}

impl Checked {
    pub(crate) fn asset_id(&self) -> &str {
        &self.metadata.asset_id
    }

    pub(crate) fn snapshots(&self) -> Vec<ComponentSnapshot> {
        vec![ComponentSnapshot {
            role: "motion".into(),
            version: self.metadata.version_id.clone(),
            measured_sha256: self.structure.sha256.clone(),
        }]
    }
}

pub(crate) fn check_owner(
    port: &mut impl LoadOwner,
    version: &str,
    edited: bool,
) -> Result<Checked, AcceptanceError> {
    let owner = port.load_local_retime_owner(version, edited)?;
    let metadata = &owner.metadata;
    if metadata.version_id != version
        || !super::staging_domain::id_ok(&metadata.asset_id)
        || metadata.source != SOURCE
        || metadata.usage_scope != "LOCAL_TEST_ONLY"
        || !metadata.authorized
        || !metadata.source_format.eq_ignore_ascii_case("GLB")
    {
        return Err(AcceptanceError::InvalidInput("local retime owner scope"));
    }
    if owner.structure.sha256 != metadata.content_hash
        || owner.structure.format_status != "PASS"
        || owner.structure.role_status != "PASS"
    {
        return Err(AcceptanceError::InvalidInput(
            "local retime GLB bytes or animated character role",
        ));
    }
    Ok(owner)
}

pub(crate) fn check_pair(
    port: &mut impl LoadOwner,
    base: &str,
    edited: &str,
) -> Result<(Checked, Checked), AcceptanceError> {
    let base = check_owner(port, base, false)?;
    let edited = check_owner(port, edited, true)?;
    let before = &base.metadata;
    let after = &edited.metadata;
    if before.asset_id != after.asset_id
        || before.input_id != after.input_id
        || before.authorization != after.authorization
        || before.license_id != after.license_id
    {
        return Err(AcceptanceError::InvalidInput(
            "local retime source identity or authority changed",
        ));
    }
    let left = &base.sweep;
    let right = &edited.sweep;
    if left.locked_json != right.locked_json || left.locked_bin != right.locked_bin {
        return Err(AcceptanceError::InvalidInput(
            "locked GLB JSON or BIN changed",
        ));
    }
    if left.times.len() != right.times.len()
        || left
            .times
            .iter()
            .zip(&right.times)
            .any(|(&before, &after)| {
                let expected = if before <= SPLIT {
                    before
                } else {
                    let split = f64::from(SPLIT);
                    (split + 2.0 * (f64::from(before) - split)) as f32
                };
                expected.to_bits() != after.to_bits()
            })
    {
        return Err(AcceptanceError::InvalidInput(
            "sweep samples differ from the recovery retime",
        ));
    }
    Ok((base, edited))
}

pub(crate) fn recheck(
    port: &mut impl LoadOwner,
    candidate: &Candidate,
) -> Result<AcceptanceReport, AcceptanceError> {
    if candidate.scope != STRUCTURE
        || candidate.source != SOURCE
        || candidate.editable != ["motion"]
    {
        return Err(AcceptanceError::InvalidInput("local retime frozen scope"));
    }
    let (base, edited) = check_pair(port, &candidate.base_version, &candidate.candidate_version)?;
    if base.snapshots() != candidate.base || edited.snapshots() != candidate.proposed {
        return Err(AcceptanceError::InvalidInput(
            "local retime frozen owner drift",
        ));
    }
    Ok(AcceptanceReport {
        scope: STRUCTURE.into(),
        source: SOURCE.into(),
        components: vec![base.structure, edited.structure],
        not_run: [
            "AUTHORIZATION_AND_LICENSE",
            "VISUAL_AND_PRODUCT_QUALITY",
            "ENGINE_RUNTIME",
            "SEMANTIC",
            "PRODUCTION",
        ]
        .map(String::from)
        .into(),
    })
}

// The motion snapshot binds the actual compound owner; its locked bytes are proven by compare.
pub(crate) fn catalog_refs<'a>(
    scope: &str,
    snapshots: &'a [ComponentSnapshot],
) -> &'a [ComponentSnapshot] {
    if scope == STRUCTURE { &[] } else { snapshots }
}
