# Coverage of the generic tools

Index built 2026-12-17.

Each member of a dispatchable type in the API index, and what `se_get` and `se_call` do with it. Made by `solidedge-mcp coverage`; counts only.

## Totals

| Verdict | Members | Share |
| --- | ---: | ---: |
| Reachable by `se_get` | 11,848 | 57.0% |
| Reachable by `se_call` (full mode) | 4,855 | 23.4% |
| Refused: only in the help, no signature | 0 | 0.0% |
| Refused: restricted | 438 | 2.1% |
| Refused: event | 95 | 0.5% |
| Refused: write-only property | 16 | 0.1% |
| Refused: variable arguments | 0 | 0.0% |
| Refused: by-reference output parameter | 2,699 | 13.0% |
| Refused: a parameter type that cannot be passed | 667 | 3.2% |
| Refused: denied by name in every mode | 172 | 0.8% |
| All members | 20,790 | 100.0% |

Properties that can be written: 4,384. No tool writes properties; the readable ones count as reachable by `se_get` above.

## Methods `se_call` runs, by mode

| Mode | Methods | Share of reachable methods |
| --- | ---: | ---: |
| readonly | 442 | 9.1% |
| engineer | 442 | 9.1% |
| full | 4,855 | 100.0% |

## Parameter types that cannot be passed

| Reason | Members | Share of all members |
| --- | ---: | ---: |
| Array of objects | 471 | 2.3% |
| Record or unknown named type | 3 | 0.0% |
| Date, currency or decimal | 0 | 0.0% |
| Other | 193 | 0.9% |
| All parameter refusals | 667 | 3.2% |

## By library

| Library | Members | `se_get` | `se_call` | Refused |
| --- | ---: | ---: | ---: | ---: |
| SolidEdgePart | 9,066 | 5,221 | 1,768 | 2,077 |
| SolidEdgeFrameworkSupport | 3,332 | 1,901 | 1,068 | 363 |
| SolidEdgeAssembly | 2,506 | 1,285 | 715 | 506 |
| SolidEdgeDraft | 2,192 | 1,621 | 352 | 219 |
| SolidEdgeFramework | 1,882 | 831 | 566 | 485 |
| DDMSEAPILib | 649 | 456 | 86 | 107 |
| SolidEdgeGeometry | 417 | 241 | 39 | 137 |
| RevisionManager | 158 | 43 | 56 | 59 |
| DesignManager | 155 | 43 | 53 | 59 |
| CAEInterfaces | 63 | 29 | 26 | 8 |
| PFCOM | 59 | 28 | 20 | 11 |
| StructureEditor | 53 | 5 | 28 | 20 |
| SEStructViewXLib | 47 | 27 | 12 | 8 |
| StdParts | 44 | 26 | 13 | 5 |
| refattrlib | 36 | 36 | 0 | 0 |
| SolidEdgeFileProperties | 27 | 15 | 3 | 9 |
| PARTDYNATTR | 21 | 21 | 0 | 0 |
| SolidEdgeScreenCapture | 18 | 0 | 14 | 4 |
| SEInstallDataLib | 12 | 0 | 12 | 0 |
| InsightConnect | 11 | 4 | 5 | 2 |
| SEPreviewLib | 10 | 8 | 1 | 1 |
| SEPropViewXLib | 9 | 4 | 4 | 1 |
| SolidEdgeGateway | 5 | 0 | 5 | 0 |
| FEAnalysisAdaptorLib | 4 | 3 | 1 | 0 |
| PartFinderAppLib | 4 | 0 | 3 | 1 |
| DotNetExcel | 3 | 0 | 0 | 3 |
| DotNetEdge | 2 | 0 | 2 | 0 |
| DotNetEdge4 | 2 | 0 | 2 | 0 |
| SEPDMPropsLib | 2 | 0 | 1 | 1 |
| SeThumbnailLib | 1 | 0 | 0 | 1 |

Not counted: 205 members of 80 interfaces that are not dispatchable (no dispinterface and not dual), and 3 help pages of members of types the signatures do not have.
