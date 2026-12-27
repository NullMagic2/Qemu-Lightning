//! Module: lightning.direct3d12_umd.native_command_streams
//! Purpose: General mixed command stream validation, multi-list ExecuteCommandLists
//!          atomic batching, cross-list subresource state handoff, and split/aliasing
//!          resource barrier ledger in pure `#![no_std]` Rust.
//! Created: 2026-12-27
//! Architecture: Keeps all command-stream policy, split-barrier pairing
//!               (`BEGIN_ONLY`/`END_ONLY`), aliasing barrier tracking, and multi-list
//!               atomic validation/handoff in Rust. Thin C ABI glue only marshals WDK
//!               barrier structs and command-list handle arrays.

pub const INVALID: i32 = 0x8007_0057u32 as i32;
pub const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
pub const BUSY: i32 = 0x887A_000Au32 as i32;

/// WDK `D3D12DDI_RESOURCE_BARRIER_FLAG_*` values.
pub const BARRIER_FLAG_NONE: u32 = 0;
pub const BARRIER_FLAG_BEGIN_ONLY: u32 = 1;
pub const BARRIER_FLAG_END_ONLY: u32 = 2;

/// WDK `D3D12DDI_RESOURCE_BARRIER_TYPE_*` values.
pub const BARRIER_TYPE_TRANSITION: u32 = 0;
pub const BARRIER_TYPE_ALIASING: u32 = 1;
pub const BARRIER_TYPE_UAV: u32 = 2;

/// WDK `D3D12DDI_RESOURCE_BARRIER_ALL_SUBRESOURCES`.
pub const ALL_SUBRESOURCES: u32 = u32::MAX;

/// D3D12 resource state bits relevant to cross-list and mixed-stream validation.
pub const STATE_COMMON: u32 = 0;
pub const STATE_VERTEX_AND_CONSTANT_BUFFER: u32 = 0x1;
pub const STATE_INDEX_BUFFER: u32 = 0x2;
pub const STATE_RENDER_TARGET: u32 = 0x4;
pub const STATE_UNORDERED_ACCESS: u32 = 0x8;
pub const STATE_DEPTH_WRITE: u32 = 0x10;
pub const STATE_DEPTH_READ: u32 = 0x20;
pub const STATE_NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
pub const STATE_PIXEL_SHADER_RESOURCE: u32 = 0x80;
pub const STATE_STREAM_OUT: u32 = 0x100;
pub const STATE_INDIRECT_ARGUMENT: u32 = 0x200;
pub const STATE_COPY_DEST: u32 = 0x400;
pub const STATE_COPY_SOURCE: u32 = 0x800;
pub const STATE_RESOLVE_DEST: u32 = 0x1000;
pub const STATE_RESOLVE_SOURCE: u32 = 0x2000;
pub const STATE_GENERIC_READ: u32 = STATE_VERTEX_AND_CONSTANT_BUFFER
    | STATE_INDEX_BUFFER
    | STATE_NON_PIXEL_SHADER_RESOURCE
    | STATE_PIXEL_SHADER_RESOURCE
    | STATE_INDIRECT_ARGUMENT
    | STATE_COPY_SOURCE;

/// Per-list ledger capacity for tracked subresource transitions, split barriers,
/// and aliasing barriers.
pub const LEDGER_STATE_CAPACITY: usize = 64;
pub const LEDGER_SPLIT_CAPACITY: usize = 32;
pub const LEDGER_ALIAS_CAPACITY: usize = 32;

/// Queue type mirror matching `native_commands::QueueKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum StreamQueueKind {
    Direct = 0,
    Compute = 1,
    Copy = 2,
}

/// Every command operation class supported in general mixed command streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamOperation {
    CopyBuffer,
    CopyTexture,
    CopyImage,
    ClearRenderTarget,
    ClearDepthStencil,
    ClearUnorderedAccess,
    ResolveSubresource,
    ComputeDispatch,
    GraphicsDraw,
    ExecuteIndirectGraphics,
    ExecuteIndirectCompute,
    QueryBeginEnd,
    QueryTimestamp,
    QueryResolve,
    SetPredication,
    TransitionBarrier { flags: u32 },
    UavBarrier,
    AliasingBarrier,
}

/// Validates whether `operation` is legal on `queue_kind`.
/// `DIRECT` admits all operations in arbitrary interleaved order.
/// `COMPUTE` admits compute, copy, UAV clear, query, predication, and barriers.
/// `COPY` admits copy, timestamp/resolve query, aliasing, and copy-queue transitions.
pub const fn operation_allowed_on_queue(queue_kind: StreamQueueKind, operation: StreamOperation) -> bool {
    match queue_kind {
        StreamQueueKind::Direct => true,
        StreamQueueKind::Compute => !matches!(
            operation,
            StreamOperation::ClearRenderTarget
                | StreamOperation::ClearDepthStencil
                | StreamOperation::ResolveSubresource
                | StreamOperation::GraphicsDraw
                | StreamOperation::ExecuteIndirectGraphics
        ),
        StreamQueueKind::Copy => matches!(
            operation,
            StreamOperation::CopyBuffer
                | StreamOperation::CopyTexture
                | StreamOperation::CopyImage
                | StreamOperation::QueryTimestamp
                | StreamOperation::QueryResolve
                | StreamOperation::TransitionBarrier { .. }
                | StreamOperation::AliasingBarrier
        ),
    }
}

/// Validates WDK transition barrier flags (`NONE`, `BEGIN_ONLY`, or `END_ONLY`).
/// Rejects `BEGIN_ONLY | END_ONLY` and any unknown flag bits.
pub const fn validate_transition_flags(flags: u32) -> Result<u32, i32> {
    match flags {
        BARRIER_FLAG_NONE | BARRIER_FLAG_BEGIN_ONLY | BARRIER_FLAG_END_ONLY => Ok(flags),
        _ => Err(INVALID),
    }
}

/// Validates WDK UAV/Aliasing barrier flags (must be `NONE`).
pub const fn validate_memory_barrier_flags(flags: u32) -> Result<(), i32> {
    if flags == BARRIER_FLAG_NONE {
        Ok(())
    } else {
        Err(INVALID)
    }
}

/// Returns true if `state` can be implicitly promoted from `COMMON` (0) in D3D12.
pub const fn is_promotable_from_common(state: u32) -> bool {
    state == STATE_COPY_DEST
        || state == STATE_COPY_SOURCE
        || (state != 0 && (state & !STATE_GENERIC_READ) == 0)
}

/// Returns true if `current` is coherent with a subsequent transition's `before` state
/// (exact match, or implicit promotion from `COMMON`).
#[inline]
const fn state_matches_before(current: u32, before: u32) -> bool {
    current == before || (current == STATE_COMMON && is_promotable_from_common(before))
}

/// Returns true if two subresource selectors overlap (either equal or one is `ALL_SUBRESOURCES`).
#[inline]
pub const fn subresources_overlap(a: u32, b: u32) -> bool {
    a == b || a == ALL_SUBRESOURCES || b == ALL_SUBRESOURCES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceTransitionEntry {
    pub resource: usize,
    pub cookie: u64,
    pub subresource: u32,
    pub first_before: u32,
    pub current: u32,
    /// True if the first event on this subresource in this list was a transition
    /// (requiring `first_before` to match the predecessor list's outgoing state).
    pub requires_incoming_state: bool,
}

impl SubresourceTransitionEntry {
    const EMPTY: Self = Self {
        resource: 0,
        cookie: 0,
        subresource: 0,
        first_before: 0,
        current: 0,
        requires_incoming_state: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitBarrierEntry {
    pub resource: usize,
    pub cookie: u64,
    pub subresource: u32,
    pub before: u32,
    pub after: u32,
}

impl SplitBarrierEntry {
    const EMPTY: Self = Self {
        resource: 0,
        cookie: 0,
        subresource: 0,
        before: 0,
        after: 0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AliasingBarrierEntry {
    pub before_resource: usize,
    pub before_cookie: u64,
    pub after_resource: usize,
    pub after_cookie: u64,
}

impl AliasingBarrierEntry {
    const EMPTY: Self = Self {
        before_resource: 0,
        before_cookie: 0,
        after_resource: 0,
        after_cookie: 0,
    };
}

/// Outcome of recording a barrier into a `SubresourceStateLedger`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarrierRecordOutcome {
    /// Whether a Vulkan `vkCmdPipelineBarrier2` (`MEMORY_BARRIER`) must be emitted
    /// into the command list's `GraphicsStream`.
    pub emit_vulkan_barrier: bool,
    /// Whether the barrier completed a state transition (for `NONE` or `END_ONLY`).
    pub commit_state_transition: bool,
    /// Whether this `END_ONLY` closed a `BEGIN_ONLY` recorded in the same list.
    pub matched_local_begin: bool,
}

/// Per-command-list subresource state, split-barrier, and aliasing-barrier ledger.
/// Uses dense length-tracked arrays so common-case queries (e.g. zero open splits)
/// execute in O(1) and scans touch only active entries.
#[derive(Clone)]
pub struct SubresourceStateLedger {
    transitions: [SubresourceTransitionEntry; LEDGER_STATE_CAPACITY],
    transitions_len: usize,
    open_splits: [SplitBarrierEntry; LEDGER_SPLIT_CAPACITY],
    open_splits_len: usize,
    incoming_end_splits: [SplitBarrierEntry; LEDGER_SPLIT_CAPACITY],
    incoming_end_splits_len: usize,
    aliasing: [AliasingBarrierEntry; LEDGER_ALIAS_CAPACITY],
    aliasing_stored: usize,
    aliasing_count: usize,
}

impl Default for SubresourceStateLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl SubresourceStateLedger {
    pub const fn new() -> Self {
        Self {
            transitions: [SubresourceTransitionEntry::EMPTY; LEDGER_STATE_CAPACITY],
            transitions_len: 0,
            open_splits: [SplitBarrierEntry::EMPTY; LEDGER_SPLIT_CAPACITY],
            open_splits_len: 0,
            incoming_end_splits: [SplitBarrierEntry::EMPTY; LEDGER_SPLIT_CAPACITY],
            incoming_end_splits_len: 0,
            aliasing: [AliasingBarrierEntry::EMPTY; LEDGER_ALIAS_CAPACITY],
            aliasing_stored: 0,
            aliasing_count: 0,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.transitions_len == 0
            && self.open_splits_len == 0
            && self.incoming_end_splits_len == 0
            && self.aliasing_count == 0
    }

    #[inline]
    pub fn open_split_count(&self) -> usize {
        self.open_splits_len
    }

    #[inline]
    pub fn incoming_end_split_count(&self) -> usize {
        self.incoming_end_splits_len
    }

    #[inline]
    pub fn aliasing_count(&self) -> usize {
        self.aliasing_count
    }

    #[inline]
    pub fn has_open_split(&self, resource: usize, cookie: u64, subresource: u32) -> bool {
        if self.open_splits_len == 0 {
            return false;
        }
        self.open_splits[..self.open_splits_len].iter().any(|split| {
            split.resource == resource
                && split.cookie == cookie
                && subresources_overlap(split.subresource, subresource)
        })
    }

    pub fn current_state(&self, resource: usize, cookie: u64, subresource: u32) -> Option<u32> {
        // Single pass: exact subresource match returns immediately; track ALL_SUBRESOURCES fallback.
        let mut all_subresources_state = None;
        for entry in &self.transitions[..self.transitions_len] {
            if entry.resource == resource && entry.cookie == cookie {
                if entry.subresource == subresource {
                    return Some(entry.current);
                }
                if entry.subresource == ALL_SUBRESOURCES {
                    all_subresources_state = Some(entry.current);
                }
            }
        }
        all_subresources_state
    }

    /// Record a transition barrier (`NONE`, `BEGIN_ONLY`, or `END_ONLY`) into this list's ledger.
    pub fn record_transition(
        &mut self,
        resource: usize,
        cookie: u64,
        subresource: u32,
        before: u32,
        after: u32,
        flags: u32,
    ) -> Result<BarrierRecordOutcome, i32> {
        if resource == 0 || cookie == 0 || before == after {
            return Err(INVALID);
        }
        let flags = validate_transition_flags(flags)?;
        match flags {
            BARRIER_FLAG_BEGIN_ONLY => {
                // Cannot begin a second split transition while one is already open on an overlapping subresource.
                if self.has_open_split(resource, cookie, subresource) {
                    return Err(INVALID);
                }
                // If this list already knows the subresource's state, `before` must match (or promote from COMMON).
                if let Some(current) = self.current_state(resource, cookie, subresource) {
                    if !state_matches_before(current, before) {
                        return Err(INVALID);
                    }
                }
                if self.open_splits_len >= LEDGER_SPLIT_CAPACITY {
                    return Err(NO_MEMORY);
                }
                self.open_splits[self.open_splits_len] = SplitBarrierEntry {
                    resource,
                    cookie,
                    subresource,
                    before,
                    after,
                };
                self.open_splits_len += 1;
                Ok(BarrierRecordOutcome {
                    emit_vulkan_barrier: true,
                    commit_state_transition: false,
                    matched_local_begin: false,
                })
            }
            BARRIER_FLAG_END_ONLY => {
                // Check if there is a matching local BEGIN_ONLY split barrier.
                let local_index = self.open_splits[..self.open_splits_len]
                    .iter()
                    .position(|split| {
                        split.resource == resource
                            && split.cookie == cookie
                            && split.subresource == subresource
                    });
                let matched_local_begin = if let Some(index) = local_index {
                    let open = self.open_splits[index];
                    if open.before != before || open.after != after {
                        return Err(INVALID);
                    }
                    self.open_splits_len -= 1;
                    self.open_splits[index] = self.open_splits[self.open_splits_len];
                    true
                } else {
                    // Reject partial overlap with a different open split on the same resource.
                    if self.has_open_split(resource, cookie, subresource) {
                        return Err(INVALID);
                    }
                    // Record as an incoming END_ONLY to be paired with a predecessor list's BEGIN_ONLY.
                    if self.incoming_end_splits_len >= LEDGER_SPLIT_CAPACITY {
                        return Err(NO_MEMORY);
                    }
                    self.incoming_end_splits[self.incoming_end_splits_len] = SplitBarrierEntry {
                        resource,
                        cookie,
                        subresource,
                        before,
                        after,
                    };
                    self.incoming_end_splits_len += 1;
                    false
                };
                self.upsert_transition(
                    resource,
                    cookie,
                    subresource,
                    before,
                    after,
                    !matched_local_begin,
                )?;
                Ok(BarrierRecordOutcome {
                    emit_vulkan_barrier: true,
                    commit_state_transition: true,
                    matched_local_begin,
                })
            }
            BARRIER_FLAG_NONE => {
                // Cannot issue a full transition while a split transition is open on an overlapping subresource.
                if self.has_open_split(resource, cookie, subresource) {
                    return Err(INVALID);
                }
                if let Some(current) = self.current_state(resource, cookie, subresource) {
                    if !state_matches_before(current, before) {
                        return Err(INVALID);
                    }
                }
                self.upsert_transition(resource, cookie, subresource, before, after, true)?;
                Ok(BarrierRecordOutcome {
                    emit_vulkan_barrier: false,
                    commit_state_transition: true,
                    matched_local_begin: false,
                })
            }
            _ => Err(INVALID),
        }
    }

    /// Record an aliasing barrier (`D3D12DDI_RESOURCE_BARRIER_TYPE_ALIASING`).
    /// Either or both of `before` and `after` may be `(0, 0)` (NULL).
    pub fn record_aliasing(
        &mut self,
        before_resource: usize,
        before_cookie: u64,
        after_resource: usize,
        after_cookie: u64,
        flags: u32,
    ) -> Result<BarrierRecordOutcome, i32> {
        validate_memory_barrier_flags(flags)?;
        if (before_resource == 0) != (before_cookie == 0)
            || (after_resource == 0) != (after_cookie == 0)
        {
            return Err(INVALID);
        }
        // An aliasing barrier cannot be issued on a resource with an open split transition.
        if before_resource != 0
            && self.has_open_split(before_resource, before_cookie, ALL_SUBRESOURCES)
        {
            return Err(INVALID);
        }
        if after_resource != 0
            && self.has_open_split(after_resource, after_cookie, ALL_SUBRESOURCES)
        {
            return Err(INVALID);
        }
        if self.aliasing_stored < LEDGER_ALIAS_CAPACITY {
            self.aliasing[self.aliasing_stored] = AliasingBarrierEntry {
                before_resource,
                before_cookie,
                after_resource,
                after_cookie,
            };
            self.aliasing_stored += 1;
        }
        self.aliasing_count = self.aliasing_count.saturating_add(1);
        Ok(BarrierRecordOutcome {
            emit_vulkan_barrier: true,
            commit_state_transition: false,
            matched_local_begin: false,
        })
    }

    fn upsert_transition(
        &mut self,
        resource: usize,
        cookie: u64,
        subresource: u32,
        before: u32,
        after: u32,
        require_incoming: bool,
    ) -> Result<(), i32> {
        let mut exact_found = false;
        for entry in &mut self.transitions[..self.transitions_len] {
            if entry.resource == resource && entry.cookie == cookie {
                if entry.subresource == subresource {
                    entry.current = after;
                    exact_found = true;
                    if subresource != ALL_SUBRESOURCES {
                        return Ok(());
                    }
                } else if subresource == ALL_SUBRESOURCES {
                    entry.current = after;
                }
            }
        }
        if exact_found {
            return Ok(());
        }
        if self.transitions_len >= LEDGER_STATE_CAPACITY {
            return Err(NO_MEMORY);
        }
        self.transitions[self.transitions_len] = SubresourceTransitionEntry {
            resource,
            cookie,
            subresource,
            first_before: before,
            current: after,
            requires_incoming_state: require_incoming,
        };
        self.transitions_len += 1;
        Ok(())
    }

    #[inline]
    pub fn transitions(&self) -> core::slice::Iter<'_, SubresourceTransitionEntry> {
        self.transitions[..self.transitions_len].iter()
    }

    #[inline]
    pub fn open_splits(&self) -> core::slice::Iter<'_, SplitBarrierEntry> {
        self.open_splits[..self.open_splits_len].iter()
    }

    #[inline]
    pub fn incoming_end_splits(&self) -> core::slice::Iter<'_, SplitBarrierEntry> {
        self.incoming_end_splits[..self.incoming_end_splits_len].iter()
    }
}

/// Summary of a validated multi-list batch handoff across `N` consecutive command lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchHandoffSummary {
    pub lists_validated: usize,
    pub cross_list_transitions: usize,
    pub cross_list_splits_completed: usize,
    pub trailing_open_splits: usize,
    pub total_aliasing_barriers: usize,
}

/// Validates cross-list state transitions and split-barrier handoffs across consecutive
/// command lists `0, 1, ..., N-1` in a multi-list `ExecuteCommandLists` submission.
///
/// Enforces:
/// 1. If list `i` ends with `(R, s)` in state `S_after` and list `i+1` transitions `(R, s)`
///    from `S_before`, `S_before` must equal `S_after` (or promote from `COMMON`).
/// 2. If list `i` leaves an open `BEGIN_ONLY(R, s, B -> A)` split barrier:
///    - List `i+1` (or a subsequent list in the batch) may close it with `END_ONLY(R, s, B -> A)`.
///    - A mismatched `END_ONLY(R, s, B2 -> A2)` or a conflicting transition/split on `(R, s)`
///      while the split is still open rejects the entire batch atomically with `INVALID`.
pub fn validate_batch_handoff(
    ledgers: &[Option<&SubresourceStateLedger>],
) -> Result<BatchHandoffSummary, i32> {
    let mut running_states: [(usize, u64, u32, u32); LEDGER_STATE_CAPACITY] =
        [(0, 0, 0, 0); LEDGER_STATE_CAPACITY];
    let mut running_states_len = 0usize;
    let mut running_splits: [SplitBarrierEntry; LEDGER_SPLIT_CAPACITY] =
        [SplitBarrierEntry::EMPTY; LEDGER_SPLIT_CAPACITY];
    let mut running_splits_len = 0usize;
    let mut cross_list_transitions = 0usize;
    let mut cross_list_splits_completed = 0usize;
    let mut total_aliasing_barriers = 0usize;

    for ledger in ledgers.iter().flatten() {
        total_aliasing_barriers = total_aliasing_barriers.saturating_add(ledger.aliasing_count());

        // 1. Match incoming END_ONLY splits against open splits carried from earlier lists.
        if ledger.incoming_end_splits_len != 0 && running_splits_len != 0 {
            for end_split in ledger.incoming_end_splits() {
                if let Some(pos) = running_splits[..running_splits_len].iter().position(|open| {
                    open.resource == end_split.resource
                        && open.cookie == end_split.cookie
                        && subresources_overlap(open.subresource, end_split.subresource)
                }) {
                    let open = running_splits[pos];
                    if open.subresource != end_split.subresource
                        || open.before != end_split.before
                        || open.after != end_split.after
                    {
                        return Err(INVALID);
                    }
                    running_splits_len -= 1;
                    running_splits[pos] = running_splits[running_splits_len];
                    cross_list_splits_completed += 1;
                }
            }
        }

        // 2. Check that ordinary transitions in this list are coherent with carried states
        //    and do not violate any still-open split barriers from earlier lists.
        for transition in ledger.transitions() {
            if running_splits_len != 0 {
                let was_incoming_end = ledger.incoming_end_splits_len != 0
                    && ledger.incoming_end_splits().any(|s| {
                        s.resource == transition.resource
                            && s.cookie == transition.cookie
                            && s.subresource == transition.subresource
                    });
                if !was_incoming_end
                    && running_splits[..running_splits_len].iter().any(|open| {
                        open.resource == transition.resource
                            && open.cookie == transition.cookie
                            && subresources_overlap(open.subresource, transition.subresource)
                    })
                {
                    return Err(INVALID);
                }
            }
            if running_states_len != 0 {
                if let Some(&(_, _, _, prev_state)) =
                    running_states[..running_states_len]
                        .iter()
                        .find(|&&(r, c, s, _)| {
                            r == transition.resource
                                && c == transition.cookie
                                && subresources_overlap(s, transition.subresource)
                        })
                {
                    if transition.requires_incoming_state
                        && !state_matches_before(prev_state, transition.first_before)
                    {
                        return Err(INVALID);
                    }
                    cross_list_transitions += 1;
                }
            }
        }

        // 3. Merge this list's outgoing states into running_states.
        for transition in ledger.transitions() {
            if let Some(slot) = running_states[..running_states_len]
                .iter_mut()
                .find(|(r, c, s, _)| {
                    *r == transition.resource
                        && *c == transition.cookie
                        && *s == transition.subresource
                })
            {
                slot.3 = transition.current;
            } else if running_states_len < LEDGER_STATE_CAPACITY {
                running_states[running_states_len] = (
                    transition.resource,
                    transition.cookie,
                    transition.subresource,
                    transition.current,
                );
                running_states_len += 1;
            }
        }

        // 4. Carry forward any trailing BEGIN_ONLY splits opened by this list.
        for open_split in ledger.open_splits() {
            if running_splits_len != 0
                && running_splits[..running_splits_len].iter().any(|existing| {
                    existing.resource == open_split.resource
                        && existing.cookie == open_split.cookie
                        && subresources_overlap(existing.subresource, open_split.subresource)
                })
            {
                return Err(INVALID);
            }
            // Validate open_split.before against carried state if known.
            if running_states_len != 0 {
                if let Some(&(_, _, _, prev_state)) =
                    running_states[..running_states_len]
                        .iter()
                        .find(|&&(r, c, s, _)| {
                            r == open_split.resource
                                && c == open_split.cookie
                                && subresources_overlap(s, open_split.subresource)
                        })
                {
                    if !state_matches_before(prev_state, open_split.before) {
                        return Err(INVALID);
                    }
                }
            }
            if running_splits_len >= LEDGER_SPLIT_CAPACITY {
                return Err(NO_MEMORY);
            }
            running_splits[running_splits_len] = *open_split;
            running_splits_len += 1;
        }
    }

    Ok(BatchHandoffSummary {
        lists_validated: ledgers.len(),
        cross_list_transitions,
        cross_list_splits_completed,
        trailing_open_splits: running_splits_len,
        total_aliasing_barriers,
    })
}

/// Metadata describing a target queue for atomic `ExecuteCommandLists` validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchQueueDescriptor {
    pub device: usize,
    pub device_cookie: u64,
    pub adapter: usize,
    pub kind: StreamQueueKind,
    pub fault: i32,
}

/// Metadata describing a candidate command list in an `ExecuteCommandLists` array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchListDescriptor {
    pub index: usize,
    pub device: usize,
    pub device_cookie: u64,
    pub adapter: usize,
    pub kind: StreamQueueKind,
    pub executable: bool,
    pub operating: bool,
    pub scheduled_on_other_queue: bool,
    pub buffer_transactions_ready: bool,
    pub stream_compatible: bool,
}

/// Atomically validates an entire `N`-list `ExecuteCommandLists` array before any
/// list is marked pending or enqueued on the target queue.
///
/// - `N == 0`: valid no-op on any non-faulted queue (`DIRECT`, `COMPUTE`, or `COPY`).
/// - `N >= 1`: validates queue health, per-list device/adapter/kind/executable/busy/duplicate
///   invariants, and cross-list state + split-barrier handoffs across all `N` lists.
pub fn validate_execute_command_lists_batch(
    queue: BatchQueueDescriptor,
    lists: &[BatchListDescriptor],
    ledgers: &[Option<&SubresourceStateLedger>],
) -> Result<BatchHandoffSummary, i32> {
    if queue.fault < 0 {
        return Err(queue.fault);
    }
    if lists.is_empty() {
        return Ok(BatchHandoffSummary {
            lists_validated: 0,
            cross_list_transitions: 0,
            cross_list_splits_completed: 0,
            trailing_open_splits: 0,
            total_aliasing_barriers: 0,
        });
    }
    if lists.len() != ledgers.len() {
        return Err(INVALID);
    }
    for (i, list) in lists.iter().enumerate() {
        if list.device != queue.device
            || list.device_cookie != queue.device_cookie
            || list.adapter != queue.adapter
            || list.kind != queue.kind
            || !list.executable
            || !list.buffer_transactions_ready
            || !list.stream_compatible
        {
            return Err(INVALID);
        }
        if list.operating || list.scheduled_on_other_queue {
            return Err(BUSY);
        }
        if lists[..i].iter().any(|prev| prev.index == list.index) {
            return Err(INVALID);
        }
    }
    validate_batch_handoff(ledgers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue_desc(kind: StreamQueueKind) -> BatchQueueDescriptor {
        BatchQueueDescriptor {
            device: 0x1000,
            device_cookie: 42,
            adapter: 0x2000,
            kind,
            fault: 0,
        }
    }

    fn list_desc(index: usize, kind: StreamQueueKind) -> BatchListDescriptor {
        BatchListDescriptor {
            index,
            device: 0x1000,
            device_cookie: 42,
            adapter: 0x2000,
            kind,
            executable: true,
            operating: false,
            scheduled_on_other_queue: false,
            buffer_transactions_ready: true,
            stream_compatible: true,
        }
    }

    #[test]
    fn execute_command_lists_zero_and_single_list_on_all_queue_kinds() {
        for kind in [
            StreamQueueKind::Direct,
            StreamQueueKind::Compute,
            StreamQueueKind::Copy,
        ] {
            let q = queue_desc(kind);
            // N == 0 is a valid no-op on DIRECT, COMPUTE, and COPY queues.
            let zero = validate_execute_command_lists_batch(q, &[], &[]).unwrap();
            assert_eq!(zero.lists_validated, 0);

            // N == 1 succeeds.
            let one_list = [list_desc(0, kind)];
            let one = validate_execute_command_lists_batch(q, &one_list, &[None]).unwrap();
            assert_eq!(one.lists_validated, 1);

            // Faulted queue rejects even N == 0.
            let mut faulted = q;
            faulted.fault = 0x887A_0005u32 as i32; // DXGI_ERROR_DEVICE_REMOVED
            assert_eq!(
                validate_execute_command_lists_batch(faulted, &[], &[]),
                Err(faulted.fault)
            );
        }
    }

    #[test]
    fn multi_list_four_stage_copy_compute_graphics_copy_batch_and_handoff() {
        let q = queue_desc(StreamQueueKind::Direct);
        let res_a = (0xA000usize, 101u64);
        let res_b = (0xB000usize, 202u64);

        // List 0 (Copy stage): res_a COMMON -> COPY_DEST
        let mut l0 = SubresourceStateLedger::new();
        l0.record_transition(res_a.0, res_a.1, 0, STATE_COMMON, STATE_COPY_DEST, BARRIER_FLAG_NONE)
            .unwrap();

        // List 1 (Compute stage): res_a COPY_DEST -> UNORDERED_ACCESS, res_b COMMON -> UNORDERED_ACCESS
        let mut l1 = SubresourceStateLedger::new();
        l1.record_transition(
            res_a.0,
            res_a.1,
            0,
            STATE_COPY_DEST,
            STATE_UNORDERED_ACCESS,
            BARRIER_FLAG_NONE,
        )
        .unwrap();
        l1.record_transition(
            res_b.0,
            res_b.1,
            0,
            STATE_COMMON,
            STATE_UNORDERED_ACCESS,
            BARRIER_FLAG_NONE,
        )
        .unwrap();

        // List 2 (Graphics stage): res_a UNORDERED_ACCESS -> PIXEL_SHADER_RESOURCE,
        //                          res_b UNORDERED_ACCESS -> RENDER_TARGET
        let mut l2 = SubresourceStateLedger::new();
        l2.record_transition(
            res_a.0,
            res_a.1,
            0,
            STATE_UNORDERED_ACCESS,
            STATE_PIXEL_SHADER_RESOURCE,
            BARRIER_FLAG_NONE,
        )
        .unwrap();
        l2.record_transition(
            res_b.0,
            res_b.1,
            0,
            STATE_UNORDERED_ACCESS,
            STATE_RENDER_TARGET,
            BARRIER_FLAG_NONE,
        )
        .unwrap();

        // List 3 (Copy readback stage): res_b RENDER_TARGET -> COPY_SOURCE
        let mut l3 = SubresourceStateLedger::new();
        l3.record_transition(
            res_b.0,
            res_b.1,
            0,
            STATE_RENDER_TARGET,
            STATE_COPY_SOURCE,
            BARRIER_FLAG_NONE,
        )
        .unwrap();

        let lists = [
            list_desc(0, StreamQueueKind::Direct),
            list_desc(1, StreamQueueKind::Direct),
            list_desc(2, StreamQueueKind::Direct),
            list_desc(3, StreamQueueKind::Direct),
        ];
        let ledgers = [Some(&l0), Some(&l1), Some(&l2), Some(&l3)];
        let summary = validate_execute_command_lists_batch(q, &lists, &ledgers).unwrap();
        assert_eq!(summary.lists_validated, 4);
        assert_eq!(summary.cross_list_transitions, 4);
        assert_eq!(summary.trailing_open_splits, 0);

        // If List 2 expects the wrong incoming state for res_b, the entire 4-list batch is rejected atomically.
        let mut bad_l2 = SubresourceStateLedger::new();
        bad_l2
            .record_transition(
                res_b.0,
                res_b.1,
                0,
                STATE_COPY_DEST, // mismatch: List 1 left res_b in UNORDERED_ACCESS
                STATE_RENDER_TARGET,
                BARRIER_FLAG_NONE,
            )
            .unwrap();
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &lists,
                &[Some(&l0), Some(&l1), Some(&bad_l2), Some(&l3)]
            ),
            Err(INVALID)
        );
    }

    #[test]
    fn multi_list_atomic_rejection_on_unclosed_wrong_queue_duplicate_or_busy() {
        let q = queue_desc(StreamQueueKind::Direct);
        let good = list_desc(0, StreamQueueKind::Direct);
        let good1 = list_desc(1, StreamQueueKind::Direct);
        let good2 = list_desc(2, StreamQueueKind::Direct);

        // Unclosed (not executable) list in position 3 rejects entire 4-list batch.
        let mut unclosed = list_desc(3, StreamQueueKind::Direct);
        unclosed.executable = false;
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &[good, good1, good2, unclosed],
                &[None, None, None, None]
            ),
            Err(INVALID)
        );

        // Wrong queue type (COMPUTE list on DIRECT queue) rejects entire batch.
        let wrong_kind = list_desc(3, StreamQueueKind::Compute);
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &[good, good1, good2, wrong_kind],
                &[None, None, None, None]
            ),
            Err(INVALID)
        );

        // Duplicate list in the same batch rejects atomically.
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &[good, good1, good, good2],
                &[None, None, None, None]
            ),
            Err(INVALID)
        );

        // Busy / already operating list rejects with BUSY.
        let mut busy = list_desc(3, StreamQueueKind::Direct);
        busy.operating = true;
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &[good, good1, good2, busy],
                &[None, None, None, None]
            ),
            Err(BUSY)
        );

        // Cross-device list rejects with INVALID.
        let mut foreign = list_desc(3, StreamQueueKind::Direct);
        foreign.device_cookie = 999;
        assert_eq!(
            validate_execute_command_lists_batch(
                q,
                &[good, good1, good2, foreign],
                &[None, None, None, None]
            ),
            Err(INVALID)
        );
    }

    #[test]
    fn unrestricted_mixed_operations_on_direct_and_restricted_on_compute_copy() {
        let mixed_direct_sequence = [
            StreamOperation::TransitionBarrier {
                flags: BARRIER_FLAG_NONE,
            },
            StreamOperation::CopyBuffer,
            StreamOperation::CopyTexture,
            StreamOperation::ClearRenderTarget,
            StreamOperation::ClearDepthStencil,
            StreamOperation::ClearUnorderedAccess,
            StreamOperation::TransitionBarrier {
                flags: BARRIER_FLAG_BEGIN_ONLY,
            },
            StreamOperation::ComputeDispatch,
            StreamOperation::UavBarrier,
            StreamOperation::ExecuteIndirectCompute,
            StreamOperation::TransitionBarrier {
                flags: BARRIER_FLAG_END_ONLY,
            },
            StreamOperation::SetPredication,
            StreamOperation::QueryBeginEnd,
            StreamOperation::GraphicsDraw,
            StreamOperation::ExecuteIndirectGraphics,
            StreamOperation::ResolveSubresource,
            StreamOperation::AliasingBarrier,
            StreamOperation::CopyImage,
            StreamOperation::QueryTimestamp,
            StreamOperation::QueryResolve,
        ];
        for op in mixed_direct_sequence {
            assert!(
                operation_allowed_on_queue(StreamQueueKind::Direct, op),
                "DIRECT must admit {op:?} in unrestricted mixed streams"
            );
        }

        // COMPUTE forbids graphics-only ops, admits compute/copy/barriers/queries.
        assert!(!operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::GraphicsDraw
        ));
        assert!(!operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::ClearRenderTarget
        ));
        assert!(!operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::ResolveSubresource
        ));
        assert!(operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::ComputeDispatch
        ));
        assert!(operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::CopyBuffer
        ));
        assert!(operation_allowed_on_queue(
            StreamQueueKind::Compute,
            StreamOperation::AliasingBarrier
        ));

        // COPY forbids compute/graphics/UAV, admits copies, timestamps, and aliasing.
        assert!(!operation_allowed_on_queue(
            StreamQueueKind::Copy,
            StreamOperation::ComputeDispatch
        ));
        assert!(!operation_allowed_on_queue(
            StreamQueueKind::Copy,
            StreamOperation::UavBarrier
        ));
        assert!(operation_allowed_on_queue(
            StreamQueueKind::Copy,
            StreamOperation::CopyBuffer
        ));
        assert!(operation_allowed_on_queue(
            StreamQueueKind::Copy,
            StreamOperation::AliasingBarrier
        ));
    }

    #[test]
    fn split_barriers_same_list_and_cross_list_and_invalid_flag_rejection() {
        let res = (0x5000usize, 77u64);
        let mut ledger = SubresourceStateLedger::new();

        // Invalid combined flags (BEGIN_ONLY | END_ONLY) must be rejected.
        assert_eq!(
            ledger.record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_PIXEL_SHADER_RESOURCE,
                BARRIER_FLAG_BEGIN_ONLY | BARRIER_FLAG_END_ONLY
            ),
            Err(INVALID)
        );
        // Same before == after must be rejected.
        assert_eq!(
            ledger.record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_RENDER_TARGET,
                BARRIER_FLAG_BEGIN_ONLY
            ),
            Err(INVALID)
        );

        // Valid BEGIN_ONLY in same list emits Vulkan barrier and marks split open.
        let begin = ledger
            .record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_PIXEL_SHADER_RESOURCE,
                BARRIER_FLAG_BEGIN_ONLY,
            )
            .unwrap();
        assert!(begin.emit_vulkan_barrier);
        assert!(!begin.commit_state_transition);
        assert_eq!(ledger.open_split_count(), 1);

        // Duplicate BEGIN_ONLY or full transition while split is open must be rejected.
        assert_eq!(
            ledger.record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_BEGIN_ONLY
            ),
            Err(INVALID)
        );
        assert_eq!(
            ledger.record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_NONE
            ),
            Err(INVALID)
        );

        // Mismatched END_ONLY must be rejected.
        assert_eq!(
            ledger.record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_END_ONLY
            ),
            Err(INVALID)
        );

        // Matching END_ONLY closes the split, emits Vulkan barrier, and commits state.
        let end = ledger
            .record_transition(
                res.0,
                res.1,
                0,
                STATE_RENDER_TARGET,
                STATE_PIXEL_SHADER_RESOURCE,
                BARRIER_FLAG_END_ONLY,
            )
            .unwrap();
        assert!(end.emit_vulkan_barrier);
        assert!(end.commit_state_transition);
        assert!(end.matched_local_begin);
        assert_eq!(ledger.open_split_count(), 0);
        assert_eq!(
            ledger.current_state(res.0, res.1, 0),
            Some(STATE_PIXEL_SHADER_RESOURCE)
        );

        // Cross-list split barrier: List 0 opens BEGIN_ONLY, List 1 does unrelated work,
        // List 2 closes END_ONLY.
        let mut l0 = SubresourceStateLedger::new();
        l0.record_transition(
            res.0,
            res.1,
            0,
            STATE_COPY_DEST,
            STATE_UNORDERED_ACCESS,
            BARRIER_FLAG_BEGIN_ONLY,
        )
        .unwrap();
        let l1 = SubresourceStateLedger::new();
        let mut l2 = SubresourceStateLedger::new();
        let cross_end = l2
            .record_transition(
                res.0,
                res.1,
                0,
                STATE_COPY_DEST,
                STATE_UNORDERED_ACCESS,
                BARRIER_FLAG_END_ONLY,
            )
            .unwrap();
        assert!(!cross_end.matched_local_begin);
        assert_eq!(l2.incoming_end_split_count(), 1);

        let summary = validate_batch_handoff(&[Some(&l0), Some(&l1), Some(&l2)]).unwrap();
        assert_eq!(summary.cross_list_splits_completed, 1);
        assert_eq!(summary.trailing_open_splits, 0);

        // Cross-list mismatched END_ONLY must fail atomically.
        let mut bad_l2 = SubresourceStateLedger::new();
        bad_l2
            .record_transition(
                res.0,
                res.1,
                0,
                STATE_COPY_DEST,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_END_ONLY,
            )
            .unwrap();
        assert_eq!(
            validate_batch_handoff(&[Some(&l0), Some(&l1), Some(&bad_l2)]),
            Err(INVALID)
        );
    }

    #[test]
    fn aliasing_barriers_accept_null_or_live_endpoints_and_reject_split_flags() {
        let r1 = (0x6000usize, 11u64);
        let r2 = (0x7000usize, 22u64);
        let mut ledger = SubresourceStateLedger::new();

        // Non-zero flags on aliasing barrier are illegal.
        assert_eq!(
            ledger.record_aliasing(r1.0, r1.1, r2.0, r2.1, BARRIER_FLAG_BEGIN_ONLY),
            Err(INVALID)
        );
        // Half-null handle/cookie mismatch is illegal.
        assert_eq!(
            ledger.record_aliasing(r1.0, 0, r2.0, r2.1, BARRIER_FLAG_NONE),
            Err(INVALID)
        );

        // Global (NULL, NULL), (r1, NULL), (NULL, r2), and (r1, r2) aliasing barriers all succeed.
        for (b, a) in [((0, 0), (0, 0)), (r1, (0, 0)), ((0, 0), r2), (r1, r2)] {
            let out = ledger
                .record_aliasing(b.0, b.1, a.0, a.1, BARRIER_FLAG_NONE)
                .unwrap();
            assert!(out.emit_vulkan_barrier);
            assert!(!out.commit_state_transition);
        }
        assert_eq!(ledger.aliasing_count(), 4);

        // Cannot issue aliasing barrier while a split transition is open on that resource.
        ledger
            .record_transition(
                r1.0,
                r1.1,
                0,
                STATE_RENDER_TARGET,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_BEGIN_ONLY,
            )
            .unwrap();
        assert_eq!(
            ledger.record_aliasing(r1.0, r1.1, r2.0, r2.1, BARRIER_FLAG_NONE),
            Err(INVALID)
        );
    }

    #[test]
    fn large_multi_list_batch_exceeding_legacy_16_list_limit_and_common_promotion() {
        let q = queue_desc(StreamQueueKind::Direct);
        let res = (0x9000usize, 555u64);
        let mut lists = [list_desc(0, StreamQueueKind::Direct); 20];
        for (i, item) in lists.iter_mut().enumerate() {
            item.index = i;
        }
        // List 0 ends in COMMON; List 1 transitions COPY_DEST -> UNORDERED_ACCESS via COMMON promotion;
        // List 19 transitions UNORDERED_ACCESS -> COPY_SOURCE.
        let mut l0 = SubresourceStateLedger::new();
        l0.record_transition(res.0, res.1, 0, STATE_COPY_DEST, STATE_COMMON, BARRIER_FLAG_NONE)
            .unwrap();
        let mut l1 = SubresourceStateLedger::new();
        l1.record_transition(
            res.0,
            res.1,
            0,
            STATE_COPY_DEST,
            STATE_UNORDERED_ACCESS,
            BARRIER_FLAG_NONE,
        )
        .unwrap();
        let mut l19 = SubresourceStateLedger::new();
        l19.record_transition(
            res.0,
            res.1,
            0,
            STATE_UNORDERED_ACCESS,
            STATE_COPY_SOURCE,
            BARRIER_FLAG_NONE,
        )
        .unwrap();

        let mut ledgers: [Option<&SubresourceStateLedger>; 20] = [None; 20];
        ledgers[0] = Some(&l0);
        ledgers[1] = Some(&l1);
        ledgers[19] = Some(&l19);

        let summary = validate_execute_command_lists_batch(q, &lists, &ledgers).unwrap();
        assert_eq!(summary.lists_validated, 20);
        assert_eq!(summary.cross_list_transitions, 2);

        // If the 20th list is invalid (unclosed), the entire 20-list batch fails atomically.
        lists[19].executable = false;
        assert_eq!(
            validate_execute_command_lists_batch(q, &lists, &ledgers),
            Err(INVALID)
        );
    }

    #[test]
    fn all_subresources_split_barrier_overlap_and_single_list_mixed_pipeline_transitions() {
        let tex = (0x8000usize, 303u64);
        let buf = (0x8100usize, 304u64);
        let mut ledger = SubresourceStateLedger::new();

        // Single-list mixed pipeline: Copy -> Compute -> StreamOut/Graphics -> Resolve -> Aliasing -> Copy.
        ledger
            .record_transition(buf.0, buf.1, 0, STATE_COMMON, STATE_COPY_DEST, BARRIER_FLAG_NONE)
            .unwrap();
        ledger
            .record_transition(
                buf.0,
                buf.1,
                0,
                STATE_COPY_DEST,
                STATE_UNORDERED_ACCESS,
                BARRIER_FLAG_NONE,
            )
            .unwrap();
        ledger
            .record_transition(
                buf.0,
                buf.1,
                0,
                STATE_UNORDERED_ACCESS,
                STATE_STREAM_OUT,
                BARRIER_FLAG_NONE,
            )
            .unwrap();
        ledger
            .record_transition(
                buf.0,
                buf.1,
                0,
                STATE_STREAM_OUT,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_NONE,
            )
            .unwrap();
        assert_eq!(ledger.current_state(buf.0, buf.1, 0), Some(STATE_COPY_SOURCE));

        // Open split on ALL_SUBRESOURCES blocks per-subresource transitions until closed.
        ledger
            .record_transition(
                tex.0,
                tex.1,
                ALL_SUBRESOURCES,
                STATE_RENDER_TARGET,
                STATE_RESOLVE_SOURCE,
                BARRIER_FLAG_BEGIN_ONLY,
            )
            .unwrap();
        assert_eq!(
            ledger.record_transition(
                tex.0,
                tex.1,
                0,
                STATE_RENDER_TARGET,
                STATE_COPY_SOURCE,
                BARRIER_FLAG_NONE
            ),
            Err(INVALID)
        );
        // Closing with ALL_SUBRESOURCES succeeds and allows subsequent aliasing + copy transition.
        ledger
            .record_transition(
                tex.0,
                tex.1,
                ALL_SUBRESOURCES,
                STATE_RENDER_TARGET,
                STATE_RESOLVE_SOURCE,
                BARRIER_FLAG_END_ONLY,
            )
            .unwrap();
        ledger
            .record_aliasing(tex.0, tex.1, buf.0, buf.1, BARRIER_FLAG_NONE)
            .unwrap();
        assert_eq!(ledger.aliasing_count(), 1);
    }
}
