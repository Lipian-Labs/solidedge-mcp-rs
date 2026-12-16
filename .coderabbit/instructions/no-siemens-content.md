---
id: no-siemens-content
name: No Siemens-owned content
paths:
  - "**"
---

This repository is public and must never carry Siemens-owned material (CONTRIBUTING.md, "Siemens content"). Flag as a critical issue any added file or text that is, or looks copied from, the Solid Edge SDK or a Solid Edge installation: IDL, type libraries (`.tlb`, `.olb`), help pages or compiled help (`.chm`), sample code, interop assemblies (`Interop.*.dll`), a built API index or database, or long verbatim API descriptions. Short member names and signatures needed to call the API are fine; copied prose is not.

Test fixtures live under `crates/*/tests/fixtures/`, must be hand-written and synthetic (they mimic the shape of the real files, not their content), and must contain the marker `SYNTHETIC FIXTURE`. Tests that need the real SDK are `#[ignore]` and read it from the user's machine, never from the repository.
