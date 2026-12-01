use crate::protocol::{
    database_open_error, envelope, error, existing_database, library_outcome, read_json, source,
};
use assetweft_core::{
    LockMode,
    application::Application,
    assurance as val,
    candidate::{
        Acceptance, FixtureContract, LOCAL_MOTION_RETIME_STRUCTURE_V1, Proposal,
        RIGGED_SIMPLE_MOTION_STRUCTURE_V1,
    },
    library::ComponentRole,
    production::specification as spec,
    workflow::{Outcome, State, Step, StepRecord},
};
use clap::ArgMatches;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ContractInput {
    contract_id: String,
    max_component_bytes: u64,
    required_quality: Vec<String>,
}
struct ContractObject(FixtureContract);
impl<'de> serde::Deserialize<'de> for ContractObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ContractVisitor;
        impl<'de> serde::de::Visitor<'de> for ContractVisitor {
            type Value = ContractObject;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a fixture contract object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                let input = <ContractInput as serde::Deserialize>::deserialize(
                    serde::de::value::MapAccessDeserializer::new(map),
                )?;
                Ok(ContractObject(FixtureContract {
                    contract_id: input.contract_id,
                    max_component_bytes: input.max_component_bytes,
                    required_quality: input.required_quality,
                }))
            }
        }
        deserializer.deserialize_map(ContractVisitor)
    }
}
struct RoleInput(ComponentRole);
impl<'de> serde::Deserialize<'de> for RoleInput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        let role = match text.as_str() {
            "mesh" => ComponentRole::Mesh,
            "materials" => ComponentRole::Materials,
            "rig" => ComponentRole::Rig,
            "motion" => ComponentRole::Motion,
            "vfx" => ComponentRole::Vfx,
            "audio" => ComponentRole::Audio,
            "dialogue" => ComponentRole::Dialogue,
            _ => {
                return Err(serde::de::Error::unknown_variant(
                    &text,
                    &[
                        "mesh",
                        "materials",
                        "rig",
                        "motion",
                        "vfx",
                        "audio",
                        "dialogue",
                    ],
                ));
            }
        };
        Ok(Self(role))
    }
}
struct LockInput(LockMode);
impl<'de> serde::Deserialize<'de> for LockInput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        LockMode::parse(&text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalInput {
    id: String,
    base_version: String,
    candidate_version: String,
    expected_revision: i64,
    editable: Vec<RoleInput>,
    lock_mode: LockInput,
    contract: Option<ContractObject>,
}
struct ProposalObject(Proposal);
impl<'de> serde::Deserialize<'de> for ProposalObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ProposalVisitor;
        impl<'de> serde::de::Visitor<'de> for ProposalVisitor {
            type Value = ProposalObject;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a candidate proposal object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                let input = <ProposalInput as serde::Deserialize>::deserialize(
                    serde::de::value::MapAccessDeserializer::new(map),
                )?;
                Ok(ProposalObject(Proposal {
                    id: input.id,
                    base_version: input.base_version,
                    candidate_version: input.candidate_version,
                    expected_revision: input.expected_revision,
                    editable: input
                        .editable
                        .into_iter()
                        .map(|RoleInput(role)| role)
                        .collect(),
                    lock_mode: input.lock_mode.0,
                    contract: input.contract.map(|ContractObject(c)| c),
                }))
            }
        }
        deserializer.deserialize_map(ProposalVisitor)
    }
}
pub(super) fn candidate_write_response(
    wire: &str,
    call_id: Option<&String>,
    action: &str,
    args: &ArgMatches,
    limits: val::ValidationLimits,
) -> (i32, Value) {
    let db = args.get_one::<PathBuf>("db").expect("required");
    let finish =
        |code, status, errors, results| (code, envelope(wire, call_id, status, errors, results));
    if let Err(e) = existing_database(db) {
        return finish(2, "INVALID_INPUT", json!([e]), Value::Null);
    }
    let mut app = match Application::open_existing(db) {
        Ok(app) => app,
        Err(e) => return database_open_error(wire, call_id, e),
    };
    let result = match action {
        "initialize" => {
            let path = args.get_one::<PathBuf>("contract").expect("required");
            let ContractObject(contract) = match read_json(path, limits, "contract") {
                Ok(input) => input,
                Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
            };
            let version = args.get_one::<String>("version-id").expect("required");
            let scope = match contract.contract_id.as_str() {
                LOCAL_MOTION_RETIME_STRUCTURE_V1 => "initialized_local_motion_retime_current",
                RIGGED_SIMPLE_MOTION_STRUCTURE_V1 => "initialized_local_rigged_simple_current",
                _ => "initialized_local_fixture_current",
            };
            app.initialize_candidate_current(version, &contract)
                .map(|current| json!({"scope":scope,"current":current}))
        }
        "propose"
        | "propose-rigged-simple-motion"
        | "schedule-rigged-simple-motion"
        | "schedule-local-motion-retime" => {
            let path = args.get_one::<PathBuf>("proposal").expect("required");
            let ProposalObject(proposal) = match read_json(path, limits, "proposal") {
                Ok(input) => input,
                Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
            };
            if matches!(
                action,
                "schedule-rigged-simple-motion" | "schedule-local-motion-retime"
            ) {
                let (scope, scheduled) = if action == "schedule-local-motion-retime" {
                    (
                        "scheduled_local_motion_retime",
                        app.schedule_local_motion_retime(&proposal),
                    )
                } else {
                    (
                        "scheduled_rigged_simple_motion",
                        app.schedule_rigged_simple_motion(&proposal),
                    )
                };
                scheduled.map(|base| json!({
                    "scope": scope, "run_id": proposal.id,
                    "base_version": proposal.base_version, "expected_revision": proposal.expected_revision,
                    "candidate_version": proposal.candidate_version, "base": base
                }))
            } else if action == "propose-rigged-simple-motion" {
                app.propose_rigged_simple_motion(&proposal).map(|candidate| json!({"scope":"staged_rigged_simple_motion_candidate","candidate":candidate}))
            } else {
                app.propose_candidate(&proposal).map(|candidate| {
                    let scope = if candidate.scope == LOCAL_MOTION_RETIME_STRUCTURE_V1 {
                        "staged_local_motion_retime_candidate"
                    } else {
                        "staged_local_byte_fixture_candidate"
                    };
                    json!({"scope":scope,"candidate":candidate})
                })
            }
        }
        _ => unreachable!("clap grammar"),
    };
    match result {
        Ok(value) => finish(0, "PASS", json!([]), value),
        Err(e) => {
            let (code, status) = library_outcome(&e);
            finish(
                code,
                status,
                json!([error("candidate", status, e)]),
                Value::Null,
            )
        }
    }
}

pub(super) fn candidate_response(
    wire: &str,
    call_id: Option<&String>,
    action: &str,
    args: &ArgMatches,
) -> (i32, Value) {
    let db = args.get_one::<PathBuf>("db").expect("required");
    let id = args.get_one::<String>("candidate-id").expect("required");
    let finish =
        |code, status, errors, results| (code, envelope(wire, call_id, status, errors, results));
    if let Err(e) = existing_database(db) {
        return finish(2, "INVALID_INPUT", json!([e]), Value::Null);
    }
    let mut app = match Application::open_existing(db) {
        Ok(app) => app,
        Err(e) => return database_open_error(wire, call_id, e),
    };
    let result = match action {
        "show" => app.candidate(id).map(|candidate| {
            (
                0,
                "PASS",
                json!([]),
                json!({"scope":"stored_local_candidate_descriptor","candidate":candidate}),
            )
        }),
        "receipt" => app.candidate_attempt(id).map(|receipt| {
            (
                0,
                "PASS",
                json!([]),
                json!({"scope":"stored_local_candidate_acceptance_receipt","receipt":receipt}),
            )
        }),
        "attempt" => app.attempt_accept_candidate(id).map(|receipt| {
            let candidate = match &receipt {
                Acceptance::Accepted { candidate, .. }
                | Acceptance::Conflict { candidate, .. }
                | Acceptance::NotRun { candidate, .. }
                | Acceptance::Rejected { candidate, .. } => candidate,
            };
            let scope = match candidate.scope.as_str() {
                LOCAL_MOTION_RETIME_STRUCTURE_V1 => "local_motion_retime_structure_attempt",
                RIGGED_SIMPLE_MOTION_STRUCTURE_V1 => "local_rigged_simple_structure_attempt",
                _ => "local_fixture_candidate_acceptance_attempt",
            };
            let (code, status, errors) = match &receipt {
                Acceptance::Accepted { .. } => (0, "PASS", json!([])),
                Acceptance::Rejected { .. } => (
                    1,
                    "FAIL",
                    json!([error(
                        "candidate",
                        "REJECTED",
                        match candidate.scope.as_str() {
                            LOCAL_MOTION_RETIME_STRUCTURE_V1 => "Local motion retime structure rejected",
                            RIGGED_SIMPLE_MOTION_STRUCTURE_V1 => "Rigged Simple structure rejected",
                            _ => "Local fixture candidate acceptance rejected",
                        }
                    )]),
                ),
                Acceptance::Conflict { .. } => (
                    1,
                    "FAIL",
                    json!([error(
                        "candidate",
                        "CONFLICT",
                        "Candidate expected-head/revision precondition conflict"
                    )]),
                ),
                Acceptance::NotRun { .. } => (
                    5,
                    "UNSUPPORTED",
                    json!([error(
                        "candidate",
                        "NOT_RUN",
                        match candidate.scope.as_str() {
                            LOCAL_MOTION_RETIME_STRUCTURE_V1 => "Local motion retime structure NOT_RUN; see exact core receipt",
                            RIGGED_SIMPLE_MOTION_STRUCTURE_V1 => "Rigged Simple structure NOT_RUN; see exact core receipt",
                            _ => "Local fixture candidate acceptance NOT_RUN; see exact core receipt",
                        }
                    )]),
                ),
            };
            (
                code,
                status,
                errors,
                json!({"scope":scope,"receipt":receipt}),
            )
        }),
        _ => unreachable!("clap grammar"),
    };
    match result {
        Ok((code, status, errors, value)) => finish(code, status, errors, value),
        Err(e) => {
            let (code, status) = library_outcome(&e);
            finish(
                code,
                status,
                json!([error("candidate", status, e)]),
                Value::Null,
            )
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StepInput {
    id: String,
    dependencies: Vec<String>,
}
struct StepObject(StepInput);
impl<'de> serde::Deserialize<'de> for StepObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
            type Value = StepObject;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a step object with id and dependencies")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                <StepInput as serde::Deserialize>::deserialize(
                    serde::de::value::MapAccessDeserializer::new(map),
                )
                .map(StepObject)
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OutcomeInput {
    state: String,
    raw: String,
    evidence: Option<String>,
}
struct OutcomeObject(OutcomeInput);
impl<'de> serde::Deserialize<'de> for OutcomeObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
            type Value = OutcomeObject;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an outcome object with state, raw and optional evidence")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                <OutcomeInput as serde::Deserialize>::deserialize(
                    serde::de::value::MapAccessDeserializer::new(map),
                )
                .map(OutcomeObject)
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}
fn issue_exit(code: spec::IssueCode) -> i32 {
    match code {
        spec::IssueCode::LockViolation => 4,
        spec::IssueCode::InvalidInput => 2,
        spec::IssueCode::InputIncomplete => 3,
        spec::IssueCode::Unsupported => 5,
        spec::IssueCode::Fail => 1,
    }
}
fn step_value(record: &StepRecord) -> Result<Value, String> {
    let (state, raw, evidence) = match (&record.state, record.outcome.as_ref()) {
        (State::Pending, None) => ("pending", None, None),
        (State::Running, None) => ("running", None, None),
        (State::Succeeded, Some(Outcome::Success { raw, evidence })) => {
            ("succeeded", Some(raw.as_str()), evidence.as_deref())
        }
        (State::Failed, Some(Outcome::Failure { raw, evidence })) => {
            ("failed", Some(raw.as_str()), evidence.as_deref())
        }
        (state, outcome) => {
            return Err(format!(
                "inconsistent persisted step state: {state:?}/{outcome:?}"
            ));
        }
    };
    Ok(json!({"id":record.id,"state":state,"raw":raw,"evidence":evidence}))
}
pub(super) fn workflow_response(
    wire: &str,
    call_id: Option<&String>,
    action: &str,
    args: &ArgMatches,
    limits: val::ValidationLimits,
) -> (i32, Value) {
    let db = args.get_one::<PathBuf>("db").expect("required");
    let run = args.get_one::<String>("run-id").expect("required");
    let finish =
        |code, status, errors, results| (code, envelope(wire, call_id, status, errors, results));
    if let Err(e) = existing_database(db) {
        return finish(2, "INVALID_INPUT", json!([e]), Value::Null);
    }
    if action != "create" && run.is_empty() {
        return finish(
            2,
            "INVALID_INPUT",
            json!([error(
                "run_id",
                "INVALID_INPUT",
                "--run-id must not be empty"
            )]),
            Value::Null,
        );
    }
    let opened = if action == "status" {
        Application::open_read_only(db)
    } else {
        Application::open_existing(db)
    };
    let mut app = match opened {
        Ok(app) => app,
        Err(e) => return database_open_error(wire, call_id, e),
    };
    if action == "create" {
        let path = args.get_one::<PathBuf>("steps").expect("required");
        let input: Vec<StepObject> = match read_json(path, limits, "steps") {
            Ok(input) => input,
            Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
        };
        let steps: Vec<_> = input
            .into_iter()
            .map(|StepObject(s)| Step {
                id: s.id,
                dependencies: s.dependencies,
            })
            .collect();
        return match app.create_workflow(run, &steps) {
            Ok(()) => finish(
                0,
                "PASS",
                json!([]),
                json!({"scope":"persisted_workflow_created","run_id":run}),
            ),
            Err(e) => {
                let (code, status) = library_outcome(&e);
                finish(
                    code,
                    status,
                    json!([error("workflow", status, e)]),
                    Value::Null,
                )
            }
        };
    }
    if action == "claim" {
        return match app.claim_workflow_step(run) {
            Ok(step) => finish(
                0,
                "PASS",
                json!([]),
                json!({
                    "scope":"persisted_workflow_step_claim", "run_id":run, "step_id":step,
                }),
            ),
            Err(e) => {
                let (code, status) = library_outcome(&e);
                finish(
                    code,
                    status,
                    json!([error("workflow", status, e)]),
                    Value::Null,
                )
            }
        };
    }
    if action == "finish" {
        let step = args.get_one::<String>("step-id").expect("required");
        let path = args.get_one::<PathBuf>("outcome").expect("required");
        let OutcomeObject(input) = match read_json(path, limits, "outcome") {
            Ok(input) => input,
            Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
        };
        let outcome = match input.state.as_str() {
            "succeeded" => Outcome::Success {
                raw: input.raw,
                evidence: input.evidence,
            },
            "failed" => Outcome::Failure {
                raw: input.raw,
                evidence: input.evidence,
            },
            _ => {
                return finish(
                    2,
                    "INVALID_INPUT",
                    json!([error(
                        "outcome.state",
                        "INVALID_INPUT",
                        "state must be succeeded or failed"
                    )]),
                    Value::Null,
                );
            }
        };
        return match app.finish_workflow_step(run, step, &outcome) {
            Ok(()) => {
                let (Outcome::Success { raw, evidence } | Outcome::Failure { raw, evidence }) =
                    &outcome;
                finish(
                    0,
                    "PASS",
                    json!([]),
                    json!({
                        "scope":"persisted_workflow_step_outcome", "run_id":run, "step_id":step,
                        "outcome_source":"caller_supplied_not_executed_or_verified",
                        "outcome":{"state":input.state,"raw":raw,"evidence":evidence},
                    }),
                )
            }
            Err(e) => {
                let (code, status) = library_outcome(&e);
                finish(
                    code,
                    status,
                    json!([error("workflow", status, e)]),
                    Value::Null,
                )
            }
        };
    }
    if action == "status" {
        let steps = match app.workflow_steps(run) {
            Ok(steps) => steps,
            Err(e) => {
                let (code, status) = library_outcome(&e);
                return finish(
                    code,
                    status,
                    json!([error("workflow", status, e.to_string())]),
                    Value::Null,
                );
            }
        };
        let cancelled = match app.workflow_cancelled(run) {
            Ok(cancelled) => cancelled,
            Err(e) => {
                let (code, status) = library_outcome(&e);
                return finish(
                    code,
                    status,
                    json!([error("workflow", status, e.to_string())]),
                    Value::Null,
                );
            }
        };
        let mut projected = Vec::with_capacity(steps.len());
        for record in &steps {
            match step_value(record) {
                Ok(value) => projected.push(value),
                Err(message) => {
                    return finish(
                        1,
                        "FAIL",
                        json!([error("workflow", "FAIL", message)]),
                        Value::Null,
                    );
                }
            }
        }
        return finish(
            0,
            "PASS",
            json!([]),
            json!({
                "scope":"persisted_workflow_state",
                "snapshot":"SEQUENTIAL_STEPS_THEN_CANCELLATION_NOT_ATOMIC",
                "run_id":run,
                "cancellation_requested":cancelled,
                "steps":projected,
            }),
        );
    }
    assert_eq!(action, "cancel", "clap grammar");
    match app.cancel_workflow(run) {
        Ok(()) => finish(
            0,
            "PASS",
            json!([]),
            json!({
                "scope":"persisted_cancellation_request_only",
                "run_id":run,
                "cancellation_requested":true,
            }),
        ),
        Err(e) => {
            let (code, status) = library_outcome(&e);
            finish(
                code,
                status,
                json!([error("workflow", status, e.to_string())]),
                Value::Null,
            )
        }
    }
}

pub(super) fn plan_response(
    call_id: Option<&String>,
    args: &ArgMatches,
    limits: val::ValidationLimits,
) -> (i32, Value) {
    let finish =
        |code, status, errors, results| (code, envelope("plan", call_id, status, errors, results));
    let request: spec::GenerationSpecRequest = match read_json(
        args.get_one::<PathBuf>("request").expect("required"),
        limits,
        "request",
    ) {
        Ok(v) => v,
        Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
    };
    let context: spec::TrustedContext = match read_json(
        args.get_one::<PathBuf>("trusted-context")
            .expect("required"),
        limits,
        "trusted_context",
    ) {
        Ok(v) => v,
        Err(e) => return finish(2, "INVALID_INPUT", json!([e]), Value::Null),
    };
    let outcome = spec::validate(&request, &context);
    let code = [4, 2, 3, 5, 1]
        .into_iter()
        .find(|c| outcome.issues.iter().any(|i| issue_exit(i.code) == *c))
        .unwrap_or(0);
    let status = if code == 0 {
        spec::STATUS_DECLARATION_CONSISTENT
    } else {
        match code {
            4 => "LOCK_VIOLATION",
            2 => "INVALID_INPUT",
            3 => "INPUT_INCOMPLETE",
            5 => "UNSUPPORTED",
            _ => "FAIL",
        }
    };
    finish(
        code,
        status,
        json!(
            outcome
                .issues
                .iter()
                .map(|i| error(&i.field_path, i.code.as_str(), &i.message))
                .collect::<Vec<_>>()
        ),
        json!({
        "scope":"generation_spec_declaration_only","declaration_status":outcome.status,
        "execution":"NOT_RUN","authenticity":"NOT_VERIFIED","source":source(&outcome.source),"not_run":outcome.not_run,
        "recipe":{"description":"Read supplied base/reference declarations; describe editable and locked scope; no execution or commit",
            "base_version":request.base_version,"editable_components":request.editable_components,
            "locked_components":request.locked_components.iter().map(|l|json!({"role":l.role,"declaration":l.declaration})).collect::<Vec<_>>(),
            "output_contract":request.output_contract,"budget":request.budget.map(|b|json!({"max_calls":b.max_calls,"cost_status":b.cost_status,"cost_value":b.cost_value}))}}),
    )
}
