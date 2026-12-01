use super::{
    domain::{AcceptanceReport, Candidate, ComponentEvidence, ComponentSnapshot},
    staging_application::FrozenProposal,
    staging_domain::check_contract,
    staging_ports::{Owners, Staging, StagingError},
};
use crate::catalog::domain::{AssetVersion, FixtureContract};
use crate::{
    library::{self, LibraryError},
    storage,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;
fn invalid(s: &'static str) -> LibraryError {
    LibraryError::InvalidInput(s)
}
const MANAGED_BYTE_CEILING: u64 = super::rigged_simple::BYTE_LIMIT;
pub(crate) struct SqliteStaging<'a> {
    pub conn: &'a mut Connection,
    pub root: &'a Path,
}
impl Staging for SqliteStaging<'_> {
    fn owners(&mut self, base: &str, proposed: &str) -> Result<Owners, StagingError> {
        let base = crate::catalog::sqlite_metadata::asset_version(self.conn, base)?
            .ok_or(StagingError::InvalidInput("base version"))?;
        let proposed = crate::catalog::sqlite_metadata::asset_version(self.conn, proposed)?
            .ok_or(StagingError::InvalidInput("candidate version"))?;
        Ok(Owners {
            base_source: base.source,
            proposed_source: proposed.source,
            base_asset: base.asset_id,
            proposed_asset: proposed.asset_id,
        })
    }
    fn snapshot(
        &mut self,
        owner: &str,
        max_component_bytes: Option<u64>,
    ) -> Result<Vec<ComponentSnapshot>, StagingError> {
        snapshot(self.conn, self.root, owner, max_component_bytes).map_err(Into::into)
    }
    fn freeze(&mut self, proposal: FrozenProposal) -> Result<Candidate, StagingError> {
        freeze(self.conn, self.root, proposal.into_candidate()).map_err(Into::into)
    }
}
impl super::staging_ports::RiggedSimpleStaging for SqliteStaging<'_> {
    fn rigged_simple_snapshot(
        &mut self,
        owner: &str,
        expected_sha256: &str,
    ) -> Result<Vec<ComponentSnapshot>, StagingError> {
        rigged_simple_parts(self.conn, self.root, owner, expected_sha256).map(|owner| owner.parts)
    }
}
impl super::local_retime_application::LoadOwner for SqliteStaging<'_> {
    fn load_local_retime_owner(
        &mut self,
        version: &str,
        edited: bool,
    ) -> Result<super::local_retime_application::Checked, StagingError> {
        load_local_retime_owner(self.conn, self.root, version, edited)
    }
}

pub(crate) fn load_local_retime_owner(
    conn: &mut Connection,
    root: &Path,
    version: &str,
    edited: bool,
) -> Result<super::local_retime_application::Checked, StagingError> {
    use crate::assurance::{RoleRequirement, SourceClass, SourceDeclaration, checks};
    check_refs(conn, version, &[])?;
    let metadata = crate::catalog::sqlite_metadata::asset_version(conn, version)?
        .ok_or(StagingError::InvalidInput("local retime owner version"))?;
    let object = measure_version(conn, root, &metadata, Some(MANAGED_BYTE_CEILING))?;
    let bytes = crate::assurance::read_bounded(
        &root.join("objects").join(&object.content_hash),
        crate::assurance::ValidationLimits {
            max_bytes: object.byte_length,
        },
    )
    .map_err(|e| StagingError::Io(e.to_string()))?;
    let sweep =
        crate::motion::local_retime::inspect(&bytes, edited).map_err(StagingError::InvalidInput)?;
    let requirement = RoleRequirement::AnimatedCharacter;
    let checked = checks::validate_bytes(
        &bytes,
        requirement,
        SourceDeclaration::declared(SourceClass::Unknown),
    );
    let structure = ComponentEvidence {
        role: if edited {
            "candidate_owner"
        } else {
            "base_owner"
        }
        .into(),
        version_id: version.into(),
        sha256: checked.file_sha256,
        checker_version: checked.checker_version.into(),
        requirement: requirement.as_str().into(),
        format_status: checked.format_status.as_str().into(),
        role_status: checked.role.status.as_str().into(),
        not_run: checked.not_run.iter().map(|s| (*s).into()).collect(),
    };
    Ok(super::local_retime_application::Checked {
        metadata,
        sweep,
        structure,
    })
}
struct RiggedSimpleParts {
    metadata: crate::library::AssetVersion,
    parts: Vec<ComponentSnapshot>,
    bytes: Vec<u8>,
}

fn rigged_simple_parts(
    conn: &mut Connection,
    root: &Path,
    owner: &str,
    expected_sha256: &str,
) -> Result<RiggedSimpleParts, StagingError> {
    use crate::motion::digest;
    use crate::{
        assurance::{ValidationLimits, read_bounded},
        motion::components::rigged_simple_components,
    };
    let metadata = crate::catalog::sqlite_metadata::asset_version(conn, owner)?
        .ok_or(StagingError::InvalidInput("owner version"))?;
    if metadata.content_hash != expected_sha256
        || metadata.source_format != "GLB"
        || metadata.license_id != "CC-BY-4.0"
    {
        return Err(StagingError::InvalidInput("Rigged Simple owner profile"));
    }
    let object = measured(conn, root, owner)?;
    let bytes = read_bounded(
        &root.join("objects").join(&object.content_hash),
        ValidationLimits {
            max_bytes: object.byte_length,
        },
    )
    .map_err(|e| StagingError::Io(e.to_string()))?;
    if digest(&bytes) != expected_sha256 {
        return Err(StagingError::InvalidInput("owner byte drift"));
    }
    let mut parts = rigged_simple_components(&bytes).map_err(StagingError::InvalidInput)?;
    let refs = crate::catalog::sqlite_metadata::component_references(conn, owner)?;
    let mut snapshot = Vec::new();
    for r in refs {
        super::staging_domain::component_identity(
            &snapshot,
            r.role.as_str(),
            &r.component_version_id,
        )?;
        let index = parts
            .iter()
            .position(|(role, _)| *role == r.role)
            .ok_or(StagingError::InvalidInput("Rigged Simple component roles"))?;
        let (_, expected) = parts.swap_remove(index);
        let component =
            crate::catalog::sqlite_metadata::asset_version(conn, &r.component_version_id)?
                .ok_or(StagingError::InvalidInput("component version"))?;
        if component.source == "TEST_FIXTURE"
            || component.license_id != "CC-BY-4.0"
            || component.source_format != "JSON"
            || component.content_hash != digest(&expected)
        {
            return Err(StagingError::InvalidInput(
                "Rigged Simple component profile",
            ));
        }
        let measured = measured(conn, root, &r.component_version_id)?;
        snapshot.push(ComponentSnapshot {
            role: r.role.as_str().into(),
            version: r.component_version_id,
            measured_sha256: measured.content_hash,
        });
    }
    if !parts.is_empty() {
        return Err(StagingError::InvalidInput("Rigged Simple component roles"));
    }
    Ok(RiggedSimpleParts {
        metadata,
        parts: snapshot,
        bytes,
    })
}

pub(crate) fn inspect_rigged_owner(
    conn: &mut Connection,
    root: &Path,
    version: &str,
    pin: &str,
) -> Result<super::rigged_simple::CheckedOwner, StagingError> {
    use crate::assurance::{RoleRequirement, SourceClass, SourceDeclaration, checks};
    let owner = rigged_simple_parts(conn, root, version, pin)?;
    let base = pin == crate::assurance::rig_blender::RIGGED_SIMPLE;
    if (base && owner.metadata.source == "TEST_FIXTURE")
        || (!base && owner.metadata.source != "PROCEDURAL")
    {
        return Err(StagingError::InvalidInput(
            "Rigged Simple owner source declaration",
        ));
    }
    let requirement = RoleRequirement::AnimatedCharacter;
    let checked = checks::validate_bytes(
        &owner.bytes,
        requirement,
        SourceDeclaration::declared(
            SourceClass::parse(&owner.metadata.source).unwrap_or(SourceClass::Unknown),
        ),
    );
    let evidence = ComponentEvidence {
        role: if base {
            "base_owner"
        } else {
            "candidate_owner"
        }
        .into(),
        version_id: version.into(),
        sha256: checked.file_sha256,
        checker_version: checked.checker_version.into(),
        requirement: requirement.as_str().into(),
        format_status: checked.format_status.as_str().into(),
        role_status: checked.role.status.as_str().into(),
        not_run: checked.not_run.iter().map(|s| (*s).into()).collect(),
    };
    Ok(super::rigged_simple::CheckedOwner {
        asset_id: owner.metadata.asset_id,
        parts: owner.parts,
        structure: evidence,
    })
}

fn freeze(
    conn: &mut Connection,
    root: &Path,
    candidate: Candidate,
) -> Result<Candidate, LibraryError> {
    let encoded = serde_json::to_string(&candidate).map_err(|_| invalid("descriptor encoding"))?;
    let _guard = guard(root)?;
    for (owner, measured) in [
        (&candidate.base_version, &candidate.base),
        (&candidate.candidate_version, &candidate.proposed),
    ] {
        let measured = super::local_retime_application::catalog_refs(&candidate.scope, measured);
        let refs = crate::catalog::sqlite_metadata::component_references(conn, owner)?;
        if refs.len() != measured.len()
            || refs
                .iter()
                .zip(measured)
                .any(|(r, s)| r.role.as_str() != s.role || r.component_version_id != s.version)
        {
            return Err(invalid("references changed during measurement"));
        }
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    library::require_current(&tx)?;
    let old: Option<String> = tx
        .query_row(
            "SELECT descriptor FROM aw_candidates WHERE id=?1",
            [&candidate.id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        if old != encoded {
            return Err(invalid("changed candidate id reuse"));
        }
    } else {
        tx.execute("INSERT INTO aw_candidates(id,base_version,candidate_version,descriptor) VALUES(?1,?2,?3,?4)",params![candidate.id,candidate.base_version,candidate.candidate_version,encoded])?;
    }
    tx.commit()?;
    Ok(candidate)
}
pub(crate) fn read(conn: &Connection, id: &str) -> Result<Option<Candidate>, LibraryError> {
    library::require_current(conn)?;
    let value: Option<String> = conn
        .query_row(
            "SELECT descriptor FROM aw_candidates WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    value.map(decode_candidate).transpose()
}

fn decode_candidate(encoded: String) -> Result<Candidate, LibraryError> {
    serde_json::from_str(&encoded).map_err(|_| invalid("stored descriptor"))
}

fn list(conn: &Connection, limit: u16) -> Result<Vec<(String, Candidate)>, LibraryError> {
    library::require_current(conn)?;
    let mut stmt = conn
        .prepare("SELECT id,descriptor FROM aw_candidates ORDER BY id COLLATE BINARY LIMIT ?1")?;
    let rows = stmt.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.map(|row| {
        let (id, encoded) = row?;
        Ok((id, decode_candidate(encoded)?))
    })
    .collect()
}
pub(crate) fn snapshot(
    conn: &mut Connection,
    root: &Path,
    owner: &str,
    max_component_bytes: Option<u64>,
) -> Result<Vec<ComponentSnapshot>, LibraryError> {
    let refs = crate::catalog::sqlite_metadata::component_references(conn, owner)?;
    super::staging_domain::component_count(refs.len()).map_err(LibraryError::from)?;
    let mut result: Vec<ComponentSnapshot> = Vec::new();
    for r in refs {
        super::staging_domain::component_identity(
            &result,
            r.role.as_str(),
            &r.component_version_id,
        )
        .map_err(LibraryError::from)?;
        let metadata =
            crate::catalog::sqlite_metadata::asset_version(conn, &r.component_version_id)?
                .ok_or_else(|| invalid("component metadata"))?;
        super::staging_domain::component_source(&metadata.source).map_err(LibraryError::from)?;
        bounded_regular(
            &root.join("objects").join(&metadata.content_hash),
            max_component_bytes,
        )?;
        let object = measured(conn, root, &r.component_version_id)?;
        result.push(ComponentSnapshot {
            role: r.role.as_str().into(),
            version: r.component_version_id,
            measured_sha256: object.content_hash,
        });
    }
    Ok(result)
}

fn wait_storage<T>(
    mut operation: impl FnMut() -> Result<T, LibraryError>,
) -> Result<T, LibraryError> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match operation() {
            Err(LibraryError::Busy(_)) if std::time::Instant::now() < deadline => {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                std::thread::sleep(crate::sqlite::BUSY_BACKOFF.min(remaining));
            }
            result => return result,
        }
    }
}
pub(crate) fn guard(root: &Path) -> Result<storage::Guard, LibraryError> {
    wait_storage(|| storage::reference_guard(root))
}
fn measured(
    conn: &mut Connection,
    root: &Path,
    id: &str,
) -> Result<storage::StoredObject, LibraryError> {
    let metadata = crate::catalog::sqlite_metadata::asset_version(conn, id)?
        .ok_or_else(|| invalid("managed metadata"))?;
    measure_version(conn, root, &metadata, None)
}

pub(crate) fn remeasure_base_component(
    conn: &mut Connection,
    root: &Path,
    snapshot: &ComponentSnapshot,
    max_component_bytes: u64,
) -> Result<(), LibraryError> {
    let metadata = crate::catalog::sqlite_metadata::asset_version(conn, &snapshot.version)?
        .ok_or_else(|| invalid("managed metadata"))?;
    if metadata.content_hash != snapshot.measured_sha256 {
        return Err(invalid("base byte drift"));
    }
    let object = measure_version(conn, root, &metadata, Some(max_component_bytes))?;
    if object.content_hash != snapshot.measured_sha256 {
        return Err(invalid("base byte drift"));
    }
    Ok(())
}

fn measure_version(
    conn: &mut Connection,
    root: &Path,
    metadata: &AssetVersion,
    max_component_bytes: Option<u64>,
) -> Result<storage::StoredObject, LibraryError> {
    crate::catalog::domain::validate_version(metadata).map_err(LibraryError::from)?;
    let path = root.join("objects").join(&metadata.content_hash);
    bounded_regular(&path, max_component_bytes)?;
    wait_storage(|| {
        match crate::catalog::objects_application::managed(
            &mut crate::catalog::objects_sqlite::SqliteObjects::new(conn, root, std::io::empty()),
            &metadata.version_id,
        ) {
            Err(storage::StorageError::Busy) => {
                Err(LibraryError::Busy("storage lease deadline".into()))
            }
            Err(storage::StorageError::Library(e)) => Err(e),
            Err(e) => Err(LibraryError::Io(e.to_string())),
            Ok(value) => value.ok_or_else(|| invalid("unmanaged component")),
        }
    })
}
fn bounded_regular(path: &Path, max_component_bytes: Option<u64>) -> Result<(), LibraryError> {
    let info = std::fs::symlink_metadata(path).map_err(|e| LibraryError::Io(e.to_string()))?;
    if !info.file_type().is_file() || info.len() > MANAGED_BYTE_CEILING {
        return Err(invalid("bounded managed regular file"));
    }
    if max_component_bytes.is_some_and(|max| info.len() > max) {
        return Err(invalid("component byte limit"));
    }
    Ok(())
}
pub(crate) fn check_refs(
    conn: &mut Connection,
    owner: &str,
    measured: &[ComponentSnapshot],
) -> Result<(), LibraryError> {
    let refs = crate::catalog::sqlite_metadata::component_references(conn, owner)?;
    if refs.len() != measured.len()
        || refs
            .iter()
            .zip(measured)
            .any(|(r, s)| r.role.as_str() != s.role || r.component_version_id != s.version)
    {
        return Err(invalid("candidate reference drift"));
    }
    Ok(())
}
pub(crate) fn validate_components(
    conn: &mut Connection,
    root: &Path,
    snapshots: &[ComponentSnapshot],
    contract: &FixtureContract,
) -> Result<AcceptanceReport, LibraryError> {
    use crate::assurance::{
        RoleRequirement, SourceClass, SourceDeclaration, ValidationLimits, checks,
    };
    check_contract(contract).map_err(LibraryError::from)?;
    let mut report = AcceptanceReport {
        scope: "TEST_FIXTURE_GLB_STRUCTURE_V1".into(),
        source: "TEST_FIXTURE_DECLARATION_UNVERIFIED".into(),
        components: Vec::new(),
        not_run: vec![
            "QUALITY".into(),
            "SEMANTIC".into(),
            "AUTHORIZATION_AND_LICENSE".into(),
            "PRODUCTION".into(),
        ],
    };
    for s in snapshots {
        let role = match s.role.as_str() {
            "mesh" => RoleRequirement::StaticMesh,
            "rig" => RoleRequirement::RiggedCharacter,
            "motion" => RoleRequirement::AnimatedCharacter,
            _ => {
                report
                    .not_run
                    .push(format!("UNSUPPORTED_COMPONENT_ROLE:{}", s.role));
                continue;
            }
        };
        let metadata = crate::catalog::sqlite_metadata::asset_version(conn, &s.version)?
            .ok_or_else(|| invalid("component version"))?;
        bounded_regular(
            &root.join("objects").join(&metadata.content_hash),
            Some(contract.max_component_bytes),
        )?;
        let object = measured(conn, root, &s.version)?;
        if object.content_hash != s.measured_sha256 {
            return Err(invalid("candidate byte drift"));
        }
        if object.byte_length > contract.max_component_bytes {
            return Err(invalid("component byte limit"));
        }
        if metadata.source != "TEST_FIXTURE" || metadata.source_format != "GLB" {
            report
                .not_run
                .push(format!("UNSUPPORTED_SOURCE_OR_FORMAT:{}", s.role));
            continue;
        }
        let checked = checks::validate_file(
            &root.join("objects").join(&object.content_hash),
            role,
            SourceDeclaration::declared(SourceClass::TestFixture),
            ValidationLimits {
                max_bytes: contract.max_component_bytes,
            },
        )
        .map_err(|e| LibraryError::Io(e.to_string()))?;
        if checked.file_sha256 != s.measured_sha256 {
            return Err(invalid("validation byte drift"));
        }
        report.components.push(ComponentEvidence {
            role: s.role.clone(),
            version_id: s.version.clone(),
            sha256: checked.file_sha256,
            checker_version: checked.checker_version.into(),
            requirement: role.as_str().into(),
            format_status: checked.format_status.as_str().into(),
            role_status: checked.role.status.as_str().into(),
            not_run: checked.not_run.iter().map(|s| (*s).into()).collect(),
        });
    }
    Ok(report)
}
pub(crate) struct SqliteCandidateRead<'a> {
    pub conn: &'a Connection,
}
impl super::staging_ports::CandidateRead for SqliteCandidateRead<'_> {
    fn list(&mut self, limit: u16) -> Result<Vec<(String, Candidate)>, StagingError> {
        list(self.conn, limit).map_err(Into::into)
    }
    fn candidate(&mut self, id: &str) -> Result<Option<Candidate>, StagingError> {
        read(self.conn, id).map_err(Into::into)
    }
}
