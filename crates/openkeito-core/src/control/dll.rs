//! The block that calls a control DLL (`crate::dll`).
//!
//! The DLL is initialized at the first grid point (t = 0) and called there
//! and at every `every` grid points after it; in between its outputs are
//! held. A call changes the states of the DLL, so a grid point that is
//! evaluated twice (a run with a controller callback previews the controls
//! before it calls the callback) calls the DLL once when its inputs are the
//! same, and otherwise returns the states of the DLL to those of the last
//! call before it calls again. The states that the DLL keeps in the arrays of
//! its instance are returned; what it keeps elsewhere is not.

use openkeito_model as model;

use super::{Block, Build, Context};
use crate::dll::{DllReport, Instance};

pub(super) struct Dll {
    instance: Instance,
    inputs: Vec<usize>,
    every: u64,
    /// Grid points settled so far (0 at t = 0).
    step: u64,
    /// Inputs of the present grid point.
    values: Vec<f64>,
    /// The outputs held since the last call.
    held: Vec<f64>,
    /// The call made at the present grid point: its inputs and outputs.
    called: Option<(Vec<f64>, Vec<f64>)>,
    initialized: bool,
    /// The function that failed and its message, until the controls take it.
    failure: Option<(&'static str, String)>,
}

// SAFETY: the parts of a divided circuit, solved on several threads, read
// the controls through `&Controls` (previews of the signals, the vertices of
// carriers). The methods of this block that take `&self` read only its plain
// fields (`held` and the flags); the library and its instance are used only
// through `&mut self` (`evaluate`, `commit`, `finish`), on the thread that
// runs the time loop. Shared references to it on several threads therefore
// never touch the DLL. (It is not `Send`: the DLL stays on its thread.)
unsafe impl Sync for Dll {}

impl Dll {
    pub fn new(d: &model::Dll, b: &Build, instance: Instance) -> Self {
        Dll {
            every: instance.every_steps(),
            instance,
            inputs: b.signals(&d.inputs),
            step: 0,
            values: vec![0.0; d.inputs.len()],
            held: vec![0.0; d.outputs.len()],
            called: None,
            initialized: false,
            failure: None,
        }
    }
}

impl Block for Dll {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        if self.step % self.every != 0 {
            out.copy_from_slice(&self.held);
            return;
        }
        for (v, &k) in self.values.iter_mut().zip(&self.inputs) {
            *v = signals[k];
        }
        if let Some((inputs, outputs)) = &self.called {
            let same = inputs
                .iter()
                .zip(&self.values)
                .all(|(a, b)| a.to_bits() == b.to_bits());
            if same {
                out.copy_from_slice(outputs);
                return;
            }
            self.instance.restore_states();
        }
        if !self.initialized {
            self.initialized = true;
            if let Err(e) = self.instance.initialize() {
                self.failure = Some(e);
                out.fill(f64::NAN);
                return;
            }
        }
        match self.instance.call(ctx.t, &self.values, out) {
            Ok(()) => self.called = Some((self.values.clone(), out.to_vec())),
            Err(m) => {
                self.failure = Some(("Model_Outputs", m));
                out.fill(f64::NAN);
            }
        }
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        if let Some((_, outputs)) = self.called.take() {
            self.held = outputs;
            self.instance.keep_states();
        }
        self.step += 1;
    }
    fn failure(&mut self) -> Option<(&'static str, String)> {
        self.failure.take()
    }
    fn finish(&mut self) -> Option<DllReport> {
        Some(self.instance.finish())
    }
}
