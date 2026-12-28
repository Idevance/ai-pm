//! CUT draft revision and confirmation guards (DEV-TASK-181 WP-B; design V0.2 §2.2).
//!
//! Pure domain rules only: persistence/conditions are applied by the use-case
//! layer with conditional UPDATEs. Every content change must bump
//! `draft_revision` (invalidating older LLM reviews); confirmation requires the
//! LLM review to be on the exact current draft revision whenever the draft was
//! user-edited, and a human confirmer distinct from the LLM review actor.

/// Draft lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutStatus {
    Draft,
    Confirmed,
    Abandoned,
}

/// The draft fields relevant to the confirmation gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutDraftGuardState {
    pub status: CutStatus,
    pub draft_revision: i32,
    pub user_edited_revision: Option<i32>,
    pub llm_reviewed_revision: Option<i32>,
}

/// Why confirmation is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmReject {
    NotDraft,
    /// Content changed after the recorded LLM review, or review is missing
    /// when the draft was user-edited.
    StaleLlmReview,
    /// Review revision is ahead of the current draft (corrupt state).
    InvalidRevisionState,
}

/// Check whether the draft passes the strict LLM review version guard.
pub fn check_confirm_guard(state: &CutDraftGuardState) -> Result<(), ConfirmReject> {
    if state.status != CutStatus::Draft {
        return Err(ConfirmReject::NotDraft);
    }
    if let Some(reviewed) = state.llm_reviewed_revision {
        if reviewed > state.draft_revision {
            return Err(ConfirmReject::InvalidRevisionState);
        }
    }
    // A recorded review binds to the exact draft revision it reviewed; any
    // later content change invalidates it. User-edited drafts additionally
    // require a review to exist at all.
    let stale_review = state
        .llm_reviewed_revision
        .is_some_and(|reviewed| reviewed != state.draft_revision);
    let missing_review_for_edited = state.user_edited_revision.is_some()
        && state.llm_reviewed_revision != Some(state.draft_revision);
    if stale_review || missing_review_for_edited {
        return Err(ConfirmReject::StaleLlmReview);
    }
    Ok(())
}

/// Apply a content change (human edit / role refresh / system refresh / import):
/// bump `draft_revision`; old LLM review remains recorded but no longer matches
/// the current revision, so the guard rejects confirmation until re-reviewed.
pub fn bump_draft_revision(state: &mut CutDraftGuardState, human_edit: bool) {
    state.draft_revision += 1;
    if human_edit {
        state.user_edited_revision = Some(state.draft_revision);
    }
}

/// Record an LLM review against the current draft revision.
pub fn record_llm_review(state: &mut CutDraftGuardState) {
    state.llm_reviewed_revision = Some(state.draft_revision);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> CutDraftGuardState {
        CutDraftGuardState {
            status: CutStatus::Draft,
            draft_revision: 1,
            user_edited_revision: None,
            llm_reviewed_revision: None,
        }
    }

    #[test]
    fn unedited_draft_without_review_can_confirm() {
        assert_eq!(check_confirm_guard(&draft()), Ok(()));
    }

    #[test]
    fn edited_draft_requires_exact_current_review() {
        let mut s = draft();
        assert_eq!(check_confirm_guard(&s), Ok(()));
        bump_draft_revision(&mut s, true);
        assert_eq!(check_confirm_guard(&s), Err(ConfirmReject::StaleLlmReview));
        record_llm_review(&mut s);
        assert_eq!(check_confirm_guard(&s), Ok(()));
    }

    #[test]
    fn review_of_old_revision_cannot_confirm_new_revision() {
        let mut s = draft();
        record_llm_review(&mut s); // reviewed r1
        bump_draft_revision(&mut s, false); // role/system refresh -> r2
        assert_eq!(s.llm_reviewed_revision, Some(1));
        assert_eq!(check_confirm_guard(&s), Err(ConfirmReject::StaleLlmReview));
    }

    #[test]
    fn review_ahead_of_draft_is_invalid_and_confirmed_is_terminal() {
        let mut s = draft();
        s.llm_reviewed_revision = Some(2);
        assert_eq!(
            check_confirm_guard(&s),
            Err(ConfirmReject::InvalidRevisionState)
        );
        let mut c = draft();
        c.status = CutStatus::Confirmed;
        assert_eq!(check_confirm_guard(&c), Err(ConfirmReject::NotDraft));
    }
}
