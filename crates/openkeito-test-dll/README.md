# openkeito-test-dll

A control DLL with the IEEE/Cigre DLL interface (V1.1) for the tests of the
feature `dll` of OpenKeito: a phase-locked loop and a current control in the
rotating frame, written with the same arithmetic as the OpenKeito blocks
`pll`, `abc_to_dq0`, `sum`, `gain`, `pi_dq` and `dq0_to_abc`. Not published;
nothing of it is part of OpenKeito.

The tests (`crates/openkeito-core/tests/dll.rs`, `crates/openkeito-cli/tests/dll.rs`)
build variants of it with rustc (`build`): another sample time, another
interface version, a DLL without `Model_Outputs`, a parameter of a data type
that the interface does not define. The library (rlib) gives them
the same control law to run directly, as a reference.

The structures are written from the order and the C types of the fields that
the public description of the interface gives; no header is copied.
