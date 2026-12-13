# openkeito-model

The model format of OpenKeito, an open electromagnetic transient (EMT) simulator for power
systems: the structures of a model, of a batch file and of a schedule file, reading them
from JSON, validation, the component catalog and the JSON Schemas.

- A model is one JSON document. Units are part of the field names (`resistance_ohm`,
  `time_step_s`), unknown fields are errors, and a number without its exponent letter
  (`1.1141-6`) is an error whose hint gives the number as it should be written.
- `load_str` reads and validates a model and returns it with its warnings, or the list of
  diagnostics. Every diagnostic has a code, the path of the place in the model, a message
  and a hint that says what to change.
- `ValidatedModel` is a model that has been through `normalize` and `validate` without
  errors, the one that `load_str` returns. `ValidatedModel::new` is the only way to make
  one (also for a `Model` deserialized or built in code); it reads as the `Model` it holds,
  and a change goes through `into_model` and `new` again. It also holds what the solver
  needs of a valid model and the validation has found, derived once: the model with the
  blocks of its converters, the order of evaluation of the blocks, the compiled
  expressions, the modes of the lines, the vector groups and the generator masses.
- `FormatVersion` (module `version`) is a version of the format as a value ("0.10" is later
  than "0.9"); `VersionRule` lists what a version changed in the meaning of a model that
  leaves a field out. `normalize` writes the defaults of the declared version into a model
  (`load_str` does it), and `migrate` raises a model to a later version with the same
  meaning, or says what stops it.
- `json_schema`, `batch_json_schema` and `schedule_json_schema` give the schemas that the
  command `openkeito schema` prints; `component_catalog` gives every component and control
  block with its parameters, units, sign convention and an example.

This crate does not solve anything: `openkeito-core` is the solver, and `openkeito-cli` the
command `openkeito` and the library that runs a model and writes its results. The format,
its conventions and the diagnostics are described in the documentation of the repository
(`docs/model.md`).

Licensed under either of Apache License 2.0 or MIT at your option.
