use crate::{
    library::{self, LibraryError},
    production::{
        domain::{Acceptance, AcceptanceReport, ComponentSnapshot},
        initialization_application::VerifiedInitialization,
        initialization_ports::{
            AttemptRead, BaseOwner, Current, FixtureContract, Initialization, InitializationError,
        },
        staging_sqlite::{check_refs, guard, snapshot, validate_components},
    },
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::path::Path;

pub(crate) struct SqliteInitialization<'a> {
    pub conn: &'a mut Connection,
    pub root: &'a Path,
}
impl crate::production::rigged_simple::InspectOwner for SqliteInitialization<'_> {
    fn inspect_owner(
        &mut self,
        version: &str,
        pin: &str,
    ) -> Result<crate::production::rigged_simple::CheckedOwner, InitializationError> {
        crate::production::staging_sqlite::inspect_rigged_owner(self.conn, self.root, version, pin)
    }
}
impl crate::production::local_retime_application::LoadOwner for SqliteInitialization<'_> {
    fn load_local_retime_owner(
        &mut self,
        version: &str,
        edited: bool,
    ) -> Result<crate::production::local_retime_application::Checked, InitializationError> {
        crate::production::staging_sqlite::load_local_retime_owner(
            self.conn, self.root, version, edited,
        )
    }
}
impl Initialization for SqliteInitialization<'_> {
    fn base_owner(&mut self, version: &str) -> Result<BaseOwner, InitializationError> {
        let owner = crate::catalog::sqlite_metadata::asset_version(self.conn, version)?
            .ok_or(InitializationError::InvalidInput("base version"))?;
        Ok(BaseOwner {
            asset_id: owner.asset_id,
            source: owner.source,
        })
    }
    fn snapshot(
        &mut self,
        version: &str,
        max_component_bytes: u64,
    ) -> Result<Vec<ComponentSnapshot>, InitializationError> {
        snapshot(self.conn, self.root, version, Some(max_component_bytes)).map_err(Into::into)
    }
    fn validate(
        &mut self,
        snapshots: &[ComponentSnapshot],
        contract: &FixtureContract,
    ) -> Result<AcceptanceReport, InitializationError> {
        validate_components(self.conn, self.root, snapshots, contract).map_err(Into::into)
    }
    fn initialize(
        &mut self,
        proof: VerifiedInitialization<'_>,
    ) -> Result<Current, InitializationError> {
        initialize(self.conn, self.root, proof).map_err(Into::into)
    }
}
fn initialize(
    conn: &mut Connection,
    root: &Path,
    proof: VerifiedInitialization<'_>,
) -> Result<Current, LibraryError> {
    let (asset_id, version, contract, snapshots) = proof.into_parts();
    let _guard = guard(root)?;
    check_refs(
        conn,
        version,
        crate::production::local_retime_application::catalog_refs(
            &contract.contract_id,
            &snapshots,
        ),
    )?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = crate::catalog::sqlite_store::initialize(&tx, &asset_id, version, contract)?;
    tx.commit()?;
    Ok(result)
}
pub(crate) struct SqliteAttemptRead<'a> {
    pub conn: &'a Connection,
}
impl AttemptRead for SqliteAttemptRead<'_> {
    fn receipt(&mut self, id: &str) -> Result<Option<Acceptance>, InitializationError> {
        receipt(self.conn, id).map_err(Into::into)
    }
}
fn receipt(conn: &Connection, id: &str) -> Result<Option<Acceptance>, LibraryError> {
    library::require_current(conn)?;
    let raw: Option<String> = conn
        .query_row(
            "SELECT receipt FROM aw_candidate_attempts WHERE candidate_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|s| {
        serde_json::from_str(&s)
            .map_err(|_| LibraryError::InvalidInput("stored acceptance receipt"))
    })
    .transpose()
}
