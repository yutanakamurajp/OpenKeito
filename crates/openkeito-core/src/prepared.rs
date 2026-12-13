//! A validated model with what the solver needs from outside the model: its
//! control DLLs, loaded and compared with their blocks ([`PreparedModel`]).

use std::marker::PhantomData;
use std::path::Path;

use openkeito_model::{Diagnostic, ValidatedModel};

use crate::dll;

/// A validated model whose control DLLs are loaded and compared with their
/// blocks: what [`Simulator::prepared`](crate::Simulator::prepared) builds a
/// circuit from. [`PreparedModel::new`] is the only way to make one. The
/// DLLs are not called before the run (the IEEE/Cigre interface, module
/// `dll`). A model without dll blocks loads nothing.
///
/// It is neither `Send` nor `Sync`, with the feature `dll` or without it (an
/// opened DLL holds raw pointers into the library): a feature only adds, and
/// code that builds without `dll` builds with it.
///
/// ```compile_fail,E0277
/// fn sent<T: Send>(_: T) {}
/// fn prepared(p: openkeito_core::PreparedModel<'_>) {
///     sent(p)
/// }
/// ```
pub struct PreparedModel<'a> {
    model: &'a ValidatedModel,
    /// By the index of the block among the controls: the opened DLL of a
    /// dll block, `None` for the other blocks (empty without dll blocks).
    dlls: Vec<Option<dll::Opened>>,
    /// Not `Send` nor `Sync` in every build (see above).
    _not_send: PhantomData<*const ()>,
}

impl<'a> PreparedModel<'a> {
    /// Loads the DLLs of the dll blocks of `model`, whose paths are relative
    /// to `dir` (the folder of the model file), and compares each with its
    /// block. Returns every diagnostic found: a build that does not load
    /// DLLs (E321), a file that cannot be loaded or lacks a function
    /// (E323), and the comparison (E324–E327).
    pub fn new(
        model: &'a ValidatedModel,
        dir: &Path,
    ) -> Result<PreparedModel<'a>, Vec<Diagnostic>> {
        Ok(PreparedModel {
            model,
            dlls: dll::open(model.model(), dir)?,
            _not_send: PhantomData,
        })
    }

    /// The validated model.
    pub fn model(&self) -> &'a ValidatedModel {
        self.model
    }

    /// The model and the opened DLLs by the index of their blocks.
    pub(crate) fn into_parts(self) -> (&'a ValidatedModel, Vec<Option<dll::Opened>>) {
        (self.model, self.dlls)
    }
}

impl std::fmt::Debug for PreparedModel<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedModel")
            .field("model", &self.model.name)
            .field("dlls", &self.dlls.iter().filter(|d| d.is_some()).count())
            .finish()
    }
}
