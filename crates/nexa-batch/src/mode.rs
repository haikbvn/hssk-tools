//! Type-safe execution mode gating live writes behind explicit user confirmation.

/// Private-field proof that the user explicitly confirmed live writes
/// (via CLI `--commit` + confirmation prompt, or GUI Cancel-focused modal).
#[derive(Debug, Clone)]
pub struct LiveConfirmation(());

impl LiveConfirmation {
    /// Construct confirmation proof after CLI `--commit` confirmation succeeded.
    pub fn from_cli_commit_confirmed() -> Self {
        Self(())
    }

    /// Construct confirmation proof after the GUI Cancel-focused modal was confirmed.
    pub fn from_gui_modal_confirmed() -> Self {
        Self(())
    }
}

/// Execution mode for a batch job (`DryRun` is the safe default).
#[derive(Debug, Clone, Default)]
pub enum ExecutionMode {
    #[default]
    DryRun,
    Live(LiveConfirmation),
}

impl ExecutionMode {
    /// Returns `true` when running in dry-run mode (no live API writes or ledger mutations).
    pub fn is_dry_run(&self) -> bool {
        matches!(self, Self::DryRun)
    }

    /// Returns `true` when live writes have been explicitly confirmed.
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live(_))
    }
}
