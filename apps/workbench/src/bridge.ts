import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import type {
  CapabilityOverview, CapabilityRunResult, RunCapabilityRequest,
  ApproveBudgetRequest, BudgetAccount, BudgetIntent, BudgetOverview, ByoGpuRun, CandidateAttempt,
  CandidateHead, CandidateItem, CandidateOverview, InitHeadRequest, ProposeCandidateRequest,
  ReconcileCallRequest, ReserveCallRequest, RunByoGpuRequest,
  FeedbackRecord, FeedbackRequest, ImportRequest, ImportResult, LibrarySession, Preview, Role, Validation, VersionDetail, VersionList } from './types';

const GLB_CHUNK_BYTES = 1024 * 1024;
const GLB_MAX_BYTES = 16 * GLB_CHUNK_BYTES;

export async function fetchGlb(preview: Extract<Preview, { kind: 'GLB' }>, signal: AbortSignal) {
  const { ticket, byteLength } = preview;
  if (!ticket || !Number.isSafeInteger(byteLength) || byteLength < 1 || byteLength > GLB_MAX_BYTES) {
    throw new Error('Invalid local GLB preview receipt.');
  }
  const url = convertFileSrc(ticket, 'assetweft');
  const bytes = new Uint8Array(byteLength);
  const ranged = byteLength > GLB_CHUNK_BYTES;
  for (let start = 0; start < byteLength; start += GLB_CHUNK_BYTES) {
    signal.throwIfAborted();
    const end = Math.min(start + GLB_CHUNK_BYTES, byteLength) - 1;
    const length = end - start + 1;
    const response = await fetch(url, {
      headers: ranged ? { Range: `bytes=${start}-${end}` } : undefined,
      signal,
    });
    if (response.status !== (ranged ? 206 : 200) ||
        response.headers.get('Content-Type') !== 'model/gltf-binary' ||
        response.headers.get('Content-Length') !== String(length) ||
        (ranged && response.headers.get('Content-Range') !== `bytes ${start}-${end}/${byteLength}`)) {
      await response.body?.cancel();
      throw new Error(`Local GLB preview could not be read (HTTP ${response.status}).`);
    }
    const chunk = new Uint8Array(await response.arrayBuffer());
    signal.throwIfAborted();
    if (chunk.byteLength !== length) throw new Error('The local GLB preview was truncated.');
    bytes.set(chunk, start);
  }
  return bytes.buffer;
}

export interface WorkbenchBridge {
  capabilityOverview(): Promise<CapabilityOverview>;
  runCapabilityCheck(req: RunCapabilityRequest): Promise<CapabilityRunResult>;
  budgetOverview(limit: number): Promise<BudgetOverview>;
  approveBudget(req: ApproveBudgetRequest): Promise<BudgetAccount>;
  reserveCall(req: ReserveCallRequest): Promise<BudgetIntent>;
  cancelCall(intentId: string): Promise<BudgetIntent>;
  reconcileCall(req: ReconcileCallRequest): Promise<BudgetIntent>;
  runByoGpu(req: RunByoGpuRequest): Promise<ByoGpuRun>;
  candidateOverview(limit: number): Promise<CandidateOverview>;
  initializeCandidateHead(req: InitHeadRequest): Promise<CandidateHead>;
  proposeCandidate(req: ProposeCandidateRequest): Promise<CandidateItem>;
  attemptAcceptCandidate(candidateId: string): Promise<CandidateAttempt>;
  bootstrap(): Promise<LibrarySession | null>;
  openLibrary(dbPath: string, createIfMissing: boolean): Promise<LibrarySession>;
  listVersions(query: string, limit: number): Promise<VersionList>;
  getVersionDetail(versionId: string): Promise<VersionDetail>;
  loadPreview(versionId: string): Promise<Preview>;
  validateVersion(versionId: string, role: Role): Promise<Validation>;
  appendFeedback(req: FeedbackRequest): Promise<FeedbackRecord>;
  importLocalFile(req: ImportRequest): Promise<ImportResult>;
}

export const bridge: WorkbenchBridge = {
  capabilityOverview: () => invoke('capability_overview'),
  runCapabilityCheck: (req) => invoke('run_capability_check', { req }),
  budgetOverview: (limit) => invoke('budget_overview', { limit }),
  approveBudget: (req) => invoke('approve_budget', { req }),
  reserveCall: (req) => invoke('reserve_call', { req }),
  cancelCall: (intentId) => invoke('cancel_call', { intentId }),
  reconcileCall: (req) => invoke('reconcile_call', { req }),
  runByoGpu: (req) => invoke('run_byo_gpu', { req }),
  candidateOverview: (limit) => invoke('candidate_overview', { limit }),
  initializeCandidateHead: (req) => invoke('initialize_candidate_head', { req }),
  proposeCandidate: (req) => invoke('propose_candidate', { req }),
  attemptAcceptCandidate: (candidateId) => invoke('attempt_accept_candidate', { candidateId }),
  bootstrap: () => invoke('workbench_bootstrap_state'),
  openLibrary: (dbPath, createIfMissing) => invoke('open_library', { dbPath, createIfMissing }),
  listVersions: (query, limit) => invoke('list_versions', { query, limit }),
  getVersionDetail: (versionId) => invoke('get_version_detail', { versionId }),
  loadPreview: (versionId) => invoke('load_preview', { versionId }),
  validateVersion: (versionId, role) => invoke('validate_version', { versionId, role }),
  appendFeedback: (req) => invoke('append_feedback', { req }),
  importLocalFile: (req) => invoke('import_local_file', { req }),
};
