# Coverage of the generic tools

Index built 2026-12-17.

Each member of a dispatchable type in the API index, and what `se_get` and `se_call` do with it. Made by `solidedge-mcp coverage`; counts only.

## Totals

| Verdict | Members | Share |
| --- | ---: | ---: |
| Reachable by `se_get` | 11,849 | 57.0% |
| Reachable by `se_call` (full mode) | 7,944 | 38.2% |
| Refused: only in the help, no signature | 0 | 0.0% |
| Refused: restricted | 438 | 2.1% |
| Refused: event | 95 | 0.5% |
| Refused: write-only property | 16 | 0.1% |
| Refused: variable arguments | 0 | 0.0% |
| Refused: by-reference output parameter | 205 | 1.0% |
| Refused: a parameter type that cannot be passed | 43 | 0.2% |
| Refused: more arguments than the tools pass | 8 | 0.0% |
| Refused: denied by name in every mode | 192 | 0.9% |
| All members | 20,790 | 100.0% |

Properties that can be written: 4,384. `se_set` (full mode) writes 4,299; it refuses 37 that take parameters, 2 of a type it cannot pass, 29 on the application object, 12 by name in every mode and 5 for other reasons. The readable ones count as reachable by `se_get` above.

## Methods `se_call` runs, by mode

| Mode | Methods | Share of reachable methods |
| --- | ---: | ---: |
| readonly | 442 | 5.6% |
| engineer | 442 | 5.6% |
| full | 7,944 | 100.0% |

## Parameter types that cannot be passed

| Reason | Members | Share of all members |
| --- | ---: | ---: |
| Array of objects | 0 | 0.0% |
| Record or unknown named type | 3 | 0.0% |
| Date, currency or decimal | 0 | 0.0% |
| Other | 40 | 0.2% |
| All parameter refusals | 43 | 0.2% |

## By library

| Library | Members | `se_get` | `se_call` | Refused |
| --- | ---: | ---: | ---: | ---: |
| SolidEdgePart | 9,066 | 5,221 | 3,396 | 449 |
| SolidEdgeFrameworkSupport | 3,332 | 1,901 | 1,367 | 64 |
| SolidEdgeAssembly | 2,506 | 1,286 | 1,096 | 124 |
| SolidEdgeDraft | 2,192 | 1,621 | 496 | 75 |
| SolidEdgeFramework | 1,882 | 831 | 876 | 175 |
| DDMSEAPILib | 649 | 456 | 155 | 38 |
| SolidEdgeGeometry | 417 | 241 | 166 | 10 |
| RevisionManager | 158 | 43 | 100 | 15 |
| DesignManager | 155 | 43 | 100 | 12 |
| CAEInterfaces | 63 | 29 | 34 | 0 |
| PFCOM | 59 | 28 | 25 | 6 |
| StructureEditor | 53 | 5 | 41 | 7 |
| SEStructViewXLib | 47 | 27 | 14 | 6 |
| StdParts | 44 | 26 | 14 | 4 |
| refattrlib | 36 | 36 | 0 | 0 |
| SolidEdgeFileProperties | 27 | 15 | 6 | 6 |
| PARTDYNATTR | 21 | 21 | 0 | 0 |
| SolidEdgeScreenCapture | 18 | 0 | 18 | 0 |
| SEInstallDataLib | 12 | 0 | 12 | 0 |
| InsightConnect | 11 | 4 | 5 | 2 |
| SEPreviewLib | 10 | 8 | 1 | 1 |
| SEPropViewXLib | 9 | 4 | 4 | 1 |
| SolidEdgeGateway | 5 | 0 | 5 | 0 |
| FEAnalysisAdaptorLib | 4 | 3 | 1 | 0 |
| PartFinderAppLib | 4 | 0 | 3 | 1 |
| DotNetExcel | 3 | 0 | 3 | 0 |
| DotNetEdge | 2 | 0 | 2 | 0 |
| DotNetEdge4 | 2 | 0 | 2 | 0 |
| SEPDMPropsLib | 2 | 0 | 1 | 1 |
| SeThumbnailLib | 1 | 0 | 1 | 0 |

Not counted: 205 members of 80 interfaces that are not dispatchable (no dispinterface and not dual), and 3 help pages of members of types the signatures do not have.
