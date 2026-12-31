# EQG Zone Support Project Plan

**Updated:** 2026-10-15

The source inventory and format observations below were recorded in the original 2026-09-09 review; their counts have not been remeasured for this update.

**Tracking issue:** [#51 — EQG-only zones are never baked](https://github.com/djhenry/eqoxide_asset_server/issues/51)

**Status:** In progress. Inventory, raw binary ZON/mesh parsing, source assembly, material diagnostics and staging previews/collision assessments are implemented. The common static visual writer, source-material preparation ([PR #62](https://github.com/djhenry/eqoxide_asset_server/pull/62)), in-memory geometry bridge ([PR #64](https://github.com/djhenry/eqoxide_asset_server/pull/64)) and isolated client preview ([client PR #1152](https://github.com/djhenry/eqoxide/pull/1152)) have landed.

Client collision decoding ([PR #1160](https://github.com/djhenry/eqoxide/pull/1160)), shared visual JSON-key validation ([PR #1161](https://github.com/djhenry/eqoxide/pull/1161)), package gating/pairing ([PR #1163](https://github.com/djhenry/eqoxide/pull/1163)) and the EQG common-collision adapter ([PR #78](https://github.com/djhenry/eqoxide_asset_server/pull/78)) have landed. Source-relative query frames were discussed in [client PR #1166](https://github.com/djhenry/eqoxide/pull/1166), and client declaration support ([PR #1170](https://github.com/djhenry/eqoxide/pull/1170)) has landed; [server declaration PR #83](https://github.com/djhenry/eqoxide_asset_server/pull/83) introduced the original declaration. The current [collision contract](static-collision-contract.md) names the bounded eqoxide assertion as preservation of supplied source collision query frames; it verifies neither universal EQ/RoF2 units, game identity, importer provenance nor native query agreement. The isolated selected-WLD terrain collision frontend ([issue #84](https://github.com/djhenry/eqoxide_asset_server/issues/84)) applies the owner-selected exact coincident-position exclusion with bounded bake diagnostics; [its guide](wld-selected-terrain-bake.md) describes the shared output and remaining coverage limits.

Proximity-query preparation and arithmetic remain unresolved. The [shared material policy](shared-material-policy-design.md) now targets modern standard-glTF PBR, editable Blender materials and shared runtime lighting over exact native appearance, superseding the proposed required custom RGB extension. Material conversion, renderer implementation and visual/playability acceptance remain incomplete. Full importer routing, source coverage, regions, package activation and representative gameplay acceptance remain incomplete.

**Goal:** Bake and serve EQG zones with correct terrain, placements, collision, and region data, beginning with Crescent Reach, while reporting unsupported or incomplete resources explicitly.

**Architecture:** Reusable format readers belong in libeq. Binary EQGZ, text EQTZP and legacy WLD importers feed one source-independent GLB contract; source-specific shader, geometry and semantic decisions belong in the bake. The client selects declared capabilities and component roles. Enhanced legacy content may use the same added capabilities as EQG content. The common collision/region contracts must preserve that separation. Existing manifests carry reader/capability requirements; the approved pre-release cutover may require an updated client.

Current contracts: [static visual inspection](static-visual-contract.md) and [EQG geometry bridge](eqg-static-geometry.md). Cross-repository implementation status is tracked in [client issue #1126](https://github.com/djhenry/eqoxide/issues/1126). The staging exporters described in the detailed milestones provide research/inspection coverage; production routing and publication require the common-contract acceptance gates.

Next source boundary: [WLD common-collision plan](wld-common-collision-source-plan.md) and [selected terrain contract](wld-selected-terrain-contract.md), using existing borrowed raw geometry APIs with source-specific normalization in the baker and the same collision contract in the client. The [implementation unit](https://github.com/djhenry/eqoxide_asset_server/issues/84) follows the owner-selected bake-time exclusion of raw coincident-position faces with explicit diagnostics; other invalid required geometry still refuses. The isolated frontend adds no production routing or activation. The next [terrain membership investigation](wld-terrain-membership-inspection.md) separates verified source associations from automatic selection and native query preparation.

**Tech stack:** Rust, libeq_pfs, existing libeq_wld support, glam, image, glTF/GLB, and the existing asset-server build pipeline.

**Design basis:** The repository and RoF2 asset review associated with issue #51. This document records the project design, work breakdown, research gates, and acceptance criteria; exact parser implementations follow after their format questions are resolved.

## 1. Scope and observed coverage

Issue #51 correctly identifies S3D-only discovery as a cause of missing zones. Its count uses loose `.zon` files and does not include all archive-contained zone descriptors.

A read-only scan of the inspected RoF2 installation successfully read 1,073 EQG archives and associated loose and internal descriptors case-insensitively:

| Descriptor family | Distinct EQG archives | Without matching S3D archive |
| --- | ---: | ---: |
| Binary EQGZ v1 | 34 | 33 |
| Binary EQGZ v2 | 165 | 161 |
| Text EQTZP | 53 | 52 |
| **Total** | **252** | **246** |

These are manifest-bearing asset archives, not independently verified playable server zones. Counts are specific to the inspected installation and must be regenerated against deployment inputs. The review did not remeasure the live store's served-zone count.

There were 167 loose `.zon` files and 89 internal `.zon` files in 88 archives. Aliases and overlap mean these counts cannot simply be added. An additional archive, `pokport_gukta.eqg`, contains terrain without a discovered zone descriptor and is excluded from the 252.

Across 200 terrain-bearing archives, 206 `.ter` members were observed: 172 EQGT v3, 33 v2, and one v1. A version-3-only terrain implementation is insufficient for the full corpus.

### Representative fixtures

| Resource | Observed structure | What it exercises |
| --- | --- | --- |
| `crescent` | Loose EQGZ v2 descriptor; `ter_crescent.ter` v3; 2,342 descriptor placement records | First binary-zone milestone; substantial instancing |
| `anguish` | Internal EQGZ v1 descriptor | Archive-contained discovery and v1 placement layout |
| `guildhall` | Loose EQGZ v2 descriptor and TER v3 | Second binary fixture |
| `arcstone` | Internal `farstone.zon`, EQTZP project named `farstone`, `farstone.dat` | Project-name alias resolution and tiled terrain |
| `feerrott2` | Internal `feerrott.zon` and `feerrott.dat` | Another tiled-terrain alias |
| `oldcommons` | Multiple internal descriptors; external descriptor selects `commonlands` | Resource precedence and invalid alternate dependencies |
| `Foundation.zon` / `foundation.eqg` | Mixed filename case | Case-insensitive loose resource lookup |

### Included

- Descriptor discovery, dependency resolution, and coverage reporting.
- Binary EQGZ v1/v2 scenes, EQGT terrain, and static EQGM models.
- EQTZP projects, versioned terrain DAT data, terrain materials, and referenced object groups.
- Correct transforms, static collision, water/region integration, and door-model delivery.
- Reproducible bakes and explicit publication rules for incomplete results.

### Separate follow-up scope

General EQG character skinning, skeletal animation, equipment coverage, and complete reproduction of every visual effect are separate projects. Preserve relevant material data and disclose visual approximations, but do not make those projects prerequisites for usable zone geometry.

## 2. Existing code and reuse boundaries

| Existing code | Current behavior | Required change |
| --- | --- | --- |
| `src/build.rs::is_zone_archive` | Accepts S3D filenames using exclusions | Introduce format-aware resource discovery |
| `src/build.rs::build_zones_from_raw` | Calls the WLD zone baker | Dispatch discovered zone sources by format and collect structured outcomes |
| `src/build.rs::build_gamedata_from_raw` | Reuses discovery for WLD BSP water generation | Dispatch region generation independently of filename extension |
| `src/build.rs::build_zonedoors_from_raw` | Reads a sibling `_obj.s3d` | Resolve EQG door models through the zone dependency catalog |
| `src/zone.rs` | WLD terrain, object instances, materials, dedicated terrain collision | Preserve the WLD frontend and extract reusable scene/export responsibilities |
| `src/convert/mod.rs::parse_eqg_model` | Adapts checked libeq geometry to the static diffuse model contract | Add a separate zone adapter retaining all scene-relevant fields |
| `src/convert/mod.rs::eqg_to_glb_model` | Chooses one visual mesh and produces a static model | Keep boat behavior covered; do not use its mesh-selection heuristic for zones |
| `src/convert/mod.rs::write_glb_instanced` | Writes reusable meshes and placement nodes | Reuse and extend only where the agreed asset contract requires it |
| `src/bsp_regions.rs` | Converts WLD BSP regions into water maps | Keep format-specific decoding separate from region serialization |

The shared libeq reader retains triangle flags, vertex colors, UV sets, and raw material properties with explicit version gates. The current static converter exports primary UVs and diffuse textures, emits opaque materials, and selects one mesh by shortest filename. It rejects unsupported triangle material references instead of assigning material zero. Do not use this limited adapter as the zone scene representation: zones need the retained semantic fields and descriptor-driven model selection.

### Proposed module boundaries

These are proposed paths, not existing APIs:

Reusable binary/text format recognition and parsing belong in a new `libeq_eqg`
crate in [libeq](https://github.com/cjab/libeq), contributed from the maintained
[fork](https://github.com/djhenry/libeq). PFS already supports EQG containers and
needs no new format-specific responsibility. Keep filesystem discovery, provider
precedence, coordinate conversion, rendering approximations, and publication in
the asset server. Server modules listed below adapt parsed records rather than
duplicating the library's byte readers.

The first library contribution is a header-only `identify` API for EQGZ, EQGT,
EQGM, EQTZP, and EQOBG, exposed through an optional `eqg` facade feature. It
preserves raw binary versions and distinguishes unknown signatures from matching
truncated headers. Recognition is explicitly not full validation or parser support.
Follow-up contributions add binary ZON records, mesh records, and text/DAT readers
as separately reviewable changes. Base contributions on upstream main, excluding
unrelated changes from the fork's WLD compatibility branch.

Initial upstream contribution: [libeq PR #56](https://github.com/cjab/libeq/pull/56).
The contribution includes header identification, checked raw EQGZ v1/v2
records, and EQGT/EQGM geometry at versions 1, 2, and 3. The asset server pins the reviewed fork revision containing all three APIs;
it does not change the existing PFS/WLD dependency revisions. Static model
conversion now consumes the mesh reader. Scene importers will consume the raw
records as subsequent M2 work lands.

Raw ZON parsing preserves nullable model references, source transform values,
v2 extension words, 40-byte region records, 32-byte light records, and trailing
bytes. Header counts at offsets `0x14` and `0x18` are regions and lights,
respectively. No coordinate conversion or gameplay interpretation is performed.
An opt-in libeq corpus test exercises loose and archived binary descriptors
without distributing game assets; synthetic tests exercise malformed records.

- `src/zone_source.rs`: case-insensitive resource catalog, source selection, dependency resolution, and discovery results.
- `src/eqg/mod.rs`: importer dispatch over libeq parsed records.
- `src/eqg/mesh.rs`: adapt EQGM/EQGT geometry and material records.
- `src/eqg/zon.rs`: assemble binary EQGZ v1/v2 scenes from parsed records.
- `src/eqg/terrain.rs`: assemble EQTZP projects and decoded terrain DAT tiles.
- `src/eqg/material.rs`: source material properties and explicit export approximations.
- `src/eqg/object_group.rs`: referenced object-group resources and composed transforms.
- `src/eqg/regions.rs`: EQG water/region decoding.
- `src/zone_scene.rs`: format-neutral meshes, instances, materials, collision, regions, and diagnostics.

Add each module with the milestone that needs it. Avoid a broad rewrite of the WLD converter or speculative APIs before the corresponding importer is understood.

## 3. Shared contracts and constraints

### Discovery and dependency resolution

Discover both loose and archive-contained descriptors. Identify contents by magic/version, not extension alone. Follow model tables and project names instead of assuming `<archive-stem>.ter` or `<archive-stem>.dat`.

Preserve original names for diagnostics while using normalized lookup keys. Detect case collisions and ambiguous descriptors explicitly. Establish resource precedence against native behavior, including zones that have both S3D and EQG assets; do not silently replace an existing S3D bake based on directory iteration order.

Dependency records must identify the requesting resource, requested name, selected provider, and result. Missing required terrain/models must prevent a complete publication. Optional omissions and visual approximations must be visible in the bake report.

### Scene representation

Retain model-local geometry, material identifiers and properties, full instance matrices, render/collision roles, region information, and source dependencies. Keep collision geometry distinct from visual geometry. Preserve source properties even when the initial renderer uses a simpler representation.

Perform coordinate conversion at a defined boundary. Validate positions, winding, normals, rotation order/units, nonuniform scale, and mirrored transforms against independent fixtures. Do not assume the boat converter's axis conversion is the zone consumer's contract.

Emit flat GLB placement nodes with fully composed matrices initially. The current client traverses child nodes but reads their local matrices without accumulating parent transforms; hierarchical groups would otherwise be misplaced. Bake dedicated collision geometry into the coordinate space expected by its consumer.

### Checked parsing

Use explicit supported-version dispatch, checked arithmetic and reads, bounded counts, validated indices and string offsets, and finite transform values. Unknown versions or unsupported required records return contextual errors instead of plausible partial success.

Binary ZON v1 placements use 36-byte records. V2 uses a 40-byte prefix followed by a counted array of four-byte entries. Validate and consume the variable-length data; establish its semantics before claiming complete support. Do not apply the v1 stride to v2.

### Client compatibility

The following companion changes belong in `djhenry/eqoxide` and must be linked to this project when implementation issues are created:

1. **Collision:** `crates/eqoxide-nav/src/collision.rs` always adds expanded rendered object triangles even when a dedicated terrain collision mesh exists. Define a versioned complete-static-collision contract that replaces both terrain and static-object render-derived collision for new assets, while preserving old-bake behavior. Retain dynamic door collision separately.
2. **Regions:** `crates/eqoxide-core/src/region_map.rs` supports the existing BSP water-map v1/v2 formats. Convert EQG regions into that representation only when semantics are preserved. If not, add an explicitly versioned representation and consumer; do not reinterpret existing version numbers.
3. **Asset loading:** `crates/eqoxide-assets/src/lib.rs` must recognize any new collision/material/region metadata. Distinguish known-empty collision or known-dry regions from absent/unsupported data.

Version selection and capability negotiation must be agreed before publishing assets requiring new client semantics. Existing clients must not silently misinterpret new assets.

### Publication and observability

Report discovered sources, selected sources, unsupported formats, dependency failures, parser failures, approximations, and published zones separately. Keep resource counts distinct from unique zone counts.

Bake into clean staging directories and publish only validated outputs so stale files cannot make a failed bake appear complete. Preserve the last good manifest on failure. Align these rules with [#48](https://github.com/djhenry/eqoxide_asset_server/issues/48) and the shrink-control work in [#49](https://github.com/djhenry/eqoxide_asset_server/issues/49).

## 4. Milestones

Every milestone is a separate reviewable unit. During execution, create or link implementation issues, use isolated worktrees, run focused regression tests, and obtain independent review before merge. User-visible milestones also require an independent live acceptance test. This document does not claim any milestone has passed.

### M1 — Resource discovery and coverage reporting

**Files:** Add `src/zone_source.rs`; modify `src/build.rs`, `src/main.rs`, and `src/lib.rs`; add `tests/zone_inventory.rs` and extend `tests/build_zones.rs`.

**Dependencies:** None. Reuses issue #51 as the originating feature gap.

**First slice:** `inventory-zones` recognizes headers through `libeq_eqg`, reports
archive-contained and loose descriptors, and exposes support gaps in ordinary
bakes. It deliberately retains all descriptors without selecting native
precedence. The remaining M1 work is dependency/provider resolution and shared
terrain/door/region dispatch; the complete milestone is not yet accepted.

- [ ] Add synthetic archives covering loose/internal descriptors, case differences, aliased project names, duplicate descriptors, model-only EQGs, terrain without a descriptor, and S3D/EQG twins.
- [ ] Resolve and document native descriptor/provider precedence; ambiguous inputs must remain explicit errors until their selection rule is established.
- [ ] Build one shared source catalog for terrain, doors, and regions. Preserve established WLD conversion behavior.
- [ ] Add a structured build report and readable CLI summary with distinct unsupported and failed counts.
- [ ] Regenerate the corpus inventory from a supplied asset directory; record the method and input identity without distributing native assets.
- [ ] Verify discovery/reporting can ship while EQG importers remain unsupported, without publishing empty zones or passing EQG into WLD water parsing.

**Acceptance:** Every candidate receives a classified outcome; binary and text descriptors are recognized; case and aliases resolve deterministically; unsupported EQG zones are visible in the summary. The known inventory is reproducible for the same inputs.

### M2 — Binary ZON/TER/MOD scene import, Crescent first

**Files:** Add `src/eqg/mod.rs`, `src/eqg/mesh.rs`, `src/eqg/zon.rs`, and `src/zone_scene.rs`; modify `src/convert/mod.rs`, `src/zone.rs`, `src/build.rs`, and `src/lib.rs`; add `tests/eqg_mesh.rs` and `tests/eqg_zone.rs`.

**Dependencies:** M1. Coordinate shared collision/region fields with M3 before fixing the exported contract.

**Raw parser slice:** The libeq reader has been exercised against 200 binary
descriptors in the inspected installation (34 v1 and 166 v2). Every counted
record section consumes its input exactly. This count is descriptor files,
including overlapping loose/internal resources, rather than distinct zones.
Crescent's descriptor accounts for 176 model references, 2,342 placements,
58 regions, zero lights, and 646,120 extension words. These checks validate
record parsing; they do not establish model loading or correct scene rendering.

The mesh reader has been exercised against all 206 terrain members in the
inspected installation (one v1, 33 v2, 172 v3), plus 597 models from six fixture
archives (eight v1, 213 v2, 376 v3). Terrain records consumed their inputs exactly;
model skeletal suffixes remain explicitly opaque. The run includes 16 terrain
files with separate version-2 UV data. Independent fixture counts and vertex bit
patterns check section boundaries and attribute offsets. Version 1 and 2 vertices
use 32 bytes; version 3 uses 44 bytes. Version 2's post-triangle UV marker is
retained, including the terrain/model distinction for marker 2. These are raw
geometry checks, not evidence of texture, collision, or scene correctness.

**Source assembly slice:** `inspect-eqg-zone` takes an explicitly selected archive
and loose or internal binary descriptor. It preserves model-table slots while
deduplicating geometry, checks requested-name ambiguity, and reports exact selected
members. Crescent resolves 176 slots to 176 meshes (169,552 vertices); Guild Hall
resolves 51 to 51 (53,223 vertices); Anguish resolves 215 to 214 (345,165 vertices).
These vertex totals count each loaded mesh once, before placement instancing.
The assembler retains all placement, region, light, and extension records.
Five vertices in Crescent models contain non-finite secondary UV values; these
bits remain intact and are reported, rather than replaced or used for rendering.
No texture resolution, placement-role interpretation, world transformation, or
publication is implied by successful source assembly.

- [x] Replace the embedded static mesh byte reader with a checked libeq adapter and retain rowboat/ship regression coverage.
- [x] Contribute checked EQGZ and EQGM/EQGT byte readers to `libeq_eqg`; consume those readers through server adapters, with pinned dependency revisions and synthetic library tests.
- [x] Establish vertex layouts for EQGT/EQGM v1/v2/v3; reject other layouts explicitly in the library reader.
- [x] Add synthetic truncation, excessive-count, invalid-index, invalid-string, and raw material-reference tests for the library readers.
- [x] Parse ZON v1/v2 model tables, placements, lights, and region records, retaining uninterpreted source data and reporting its counts.
- [x] Test multiple v2 placement records with nonempty trailing arrays so an incorrect fixed stride fails deterministically.
- [x] Resolve models by descriptor references; retain material properties, flags, and vertex colors in the source scene.
**Render-preview slice:** `export-eqg-preview` exports shared geometry and
transformed instances with primary UVs and referenced diffuse textures. Terrain
is emitted once at identity; the v2 first placement is reported as a terrain
lighting record. Source rotations compose as `Rz * Ry * Rx`, followed by the
source-to-glTF basis `(x, y, z) -> (x, z, -y)`. Positive uniform scales are
supported. Synthetic tests check individual axes, combined rotations, texture
selection, deterministic output, and preservation of prior output on failure.

Native export/import acceptance covers Crescent (176 meshes, 2,341 object
instances, 122 textures), Guild Hall (51, 86, 58), and Anguish (214, 695, 89),
plus one terrain node each. Every placement is accounted for. Uncompressed RGB32
DDS decoding enables Anguish's water texture. Except for verified `Chroma_MaxC1.fx` and version-3 `Chroma_MPLBasicAT.fx` cutouts, previews remain opaque and report
omitted triangles, absent diffuse properties, and unsupported material effects.
These artifact checks do not establish collision, native material fidelity, or
live-client compatibility.

- [x] Compose placement transforms and export deterministic standalone render previews with shared geometry and explicit omissions.
- [x] Exercise Crescent, Guild Hall, and a v1 Anguish preview with native export/import acceptance.
- [ ] Establish rotations, scale, winding, and coordinate conversion using independent fixtures; compose placement transforms before production export.
- [ ] Bake Crescent, Guild Hall, and a v1 fixture in staging. Account for every placement record as emitted, intentionally nonvisual, or rejected with a reason.
- [ ] Verify geometry, textures, bounds, instancing, and deterministic output. Rendering-only previews must not be published as gameplay-complete before M3.

**Acceptance:** Crescent and a binary v1 fixture produce validated scenes without lost record alignment or unexplained missing dependencies. Shared models remain instanced. The 2,342 Crescent placement records are accounted for; this does not require 2,342 rendered nodes if some records have verified nonvisual roles.

### M3 — Gameplay contracts: collision, regions, and doors

**Files:** Add `src/eqg/regions.rs`; modify `src/zone_scene.rs`, `src/zone.rs`, `src/build.rs`, and region serialization as needed; extend `tests/bake_zone.rs` and `tests/http_api.rs`; add `tests/eqg_regions.rs`. Companion client work touches the three modules identified in Section 3 and the relevant door-loading integration.

**Dependencies:** M1; binary acceptance uses M2. Contract design can proceed alongside M2.

**Surface semantics slice:** The inspection report now exposes each material's
name, shader, and properties as raw bytes plus optional UTF-8, retaining scalar
value bits rather than converting non-finite floats into JSON nulls. Triangle
counts are grouped by the complete raw material index and flags. This supports
material research without conflating shader names with verified render states.
For example, a shader containing `AddAlpha` can have an `Opaque_` prefix; selecting
opacity solely from that prefix is unsafe. The `Chroma_MaxC1.fx` static path is now verified and exported as texture-alpha
cutout with threshold 192/255 (greater-or-equal). Guild Hall's chandelier chain
uses this path: its 64-by-64 diffuse image contains 1,124 pixels below threshold
and two exactly at threshold. Export/import acceptance checks the material mode,
threshold, and retained alpha values. Existing WLD masking remains unchanged.

Version-3 `Chroma_MPLBasicAT` now retains raw vertex alpha per primitive with
neutral white RGB and cutoff 96/255. This represents the doubled-alpha test under
the explicitly scoped static tint alpha of one. Raw color is separate from the
lighting channel; the adapter does not claim complete placement-lighting behavior.
Uncolored primitives, including `Chroma_MaxC1`, retain their own alpha behavior.
Crescent acceptance covers 24 used materials across 20 meshes; the independently
surveyed referenced vertices have full source alpha. Synthetic fixtures exercise
varying alpha and mixed shader primitives. Missing vertex colors or older mesh
versions retain the opaque fallback. Guild Hall's output remains byte-identical
to the prior commit, independently of the writer-wrapper test. Other blend
factors, coverage maps, vertex color treatment, and native culling remain pending.
All preview materials are still double-sided; no live native-client image
comparison or gameplay compatibility is claimed by these artifact checks.

The binary collision path consumes the lower 16 triangle flag bits independently
of material membership. Its default query excludes `0x1`; `0x2` is excluded only
by a particular query option and remains a default-query candidate. The report
keeps that distinction, unclassified lower bits, and the original upper bits.
An all-ones material reference is separately reported as a render sentinel;
other out-of-table indices are reported as out of range. Neither is automatically
removed from collision assessment. These are source triangle candidates, not a
claim that every candidate must become gameplay collision.

Independent byte-level survey totals, counting each descriptor-selected mesh
once before placement instancing:

| Fixture | Source triangles | Default-query candidates | Excluded by `0x1` | Hidden sentinel candidates |
| --- | ---: | ---: | ---: | ---: |
| Crescent | 122,800 | 99,701 | 23,099 | 1,854 |
| Guild Hall | 29,187 | 29,147 | 40 | 160 |
| Anguish | 224,266 | 203,562 | 20,704 | 480 |

All 480 Anguish sentinel triangles have `0x2`, demonstrating why that flag must
not be treated as universally non-solid. Native collision construction reverses
triangle order to `[0, 2, 1]`; export must validate winding against the destination
query conventions rather than copying render indices blindly.

The existing client prefers dedicated terrain collision but always adds expanded
object geometry. A complete EQG collision mesh cannot reuse that contract without
risking duplicated object collision. Before publishing, define a versioned
complete-static-collision contract and establish coordinate conversion, instance
selection, collision hulls, and dynamic-door exclusions. No collision geometry or
new manifests are emitted by this assessment slice.

`eqoxide-assets inspect-eqg-zone` reports the inline binary EQGZ region records
for the selected v1 or v2 descriptor. Each record carries its exact name bytes,
name offset and nine payload words. Water (`AWT`) and teleport (`ATP`)
markers with usable transforms expose a column-major
`source_from_normalized_box` matrix. It maps the centered box spanning
`[-1, 1]` on each axis into source X/Y/Z. The matrix scales by the signed
half-extents, applies roll, negated pitch and yaw in that order, then
translates to the region center. Region rotations truncate to integer
steps and wrap every 512 steps. The report evaluates those angles in
double precision. Unsupported names, nonfinite transforms, zero
half-extents and out-of-range rotations have distinct diagnostics. An empty list means the chosen descriptor has zero inline
records. External providers, query precedence, water behavior and teleport
destinations remain separate verification tasks.

- [x] Establish and test default-query triangle flag filtering independently of material visibility; retain special-query and unknown flags explicitly.
- [ ] Establish collision-hull selection, query options, and object-level exclusions before assigning complete gameplay collision roles.
- [ ] Define versioned complete-static-collision metadata and preserve legacy terrain-plus-object fallback only for legacy assets.
- [ ] Test visible-passable faces, invisible-solid boundaries, collision-only hulls, and absence of duplicate object collision.
- [ ] Define region export after establishing water-volume and zone-line semantics; test known-dry, unavailable, malformed, and supported region data as different outcomes.
- [ ] Extend door-model discovery to EQG dependencies; verify door naming against runtime requests and avoid baking dynamic doors as permanent static obstructions.
- [ ] Validate consumer compatibility before publication; ensure unsupported clients receive an explicit incompatibility outcome.
- [ ] Exercise asset-server delivery and live client floors, walls, doors, water where present, and zone transitions for representative binary zones.

**Acceptance:** A delivered binary zone is usable for movement and navigation. Collision uses the intended surfaces, doors remain dynamic, and unknown region data does not become a false dry result. Failed bakes preserve the last good manifest.

### M4 — EQTZP/DAT terrain and materials

**Integer topology prerequisite:** `eqg::terrain_hierarchy::Q32Hierarchy` constructs the two ordered triangle trees for a fixed 32-by-32-quad tile, with bounded fallible allocation and checked node/leaf-quad lookup ([issue #102](https://github.com/djhenry/eqoxide_asset_server/issues/102)). Each tree stores 2047 nodes including 1024 leaf triangles: 4094 records span all levels, while the 2048 leaves partition 1024 quads. The requested element payload is 49,128 bytes, excluding vector headers, allocator overhead and excess capacity. Tests cover corner ordering, index boundaries, exact internal-edge midpoint parity, negative signed area with X right/Y up, and complete quad coverage. This helper does not prepare heights, refine triangles, link neighbors, produce a GLB or activate a bake route; the full preparation profile and native surface agreement remain unverified.

**Neighbor topology prerequisite:** `eqg::terrain_neighbors::Q32Neighbors` provides the immutable four-context neighbor template ([issue #104](https://github.com/djhenry/eqoxide_asset_server/issues/104)). Its complete edge graph is checked against geometric edge matching at each hierarchy depth, including the roots' distinct child rule. An edge outside the template window is distinct from an invalid lookup and says nothing about actual source-tile availability. Prepared-state reuse, split propagation, numerical rules and final surfaces remain separate work; this helper activates no bake or query route.

**Dependency-state prerequisite:** `eqg::terrain_dependencies::propagate_once` performs one ordered, in-place sweep over optional q32 split-state views ([issue #108](https://github.com/djhenry/eqoxide_asset_server/issues/108)). Tests pin target and parent writes, reserved slot zero, raw-byte normalization, missing views and the difference between one sweep and repeated closure. The helper allocates no memory and does not interpret prepared-cache markers. Caller-seeded state tests do not establish full preparation reachability, source admission or native surface agreement; no bake or query route is enabled.

**Leaf-state prerequisite:** `eqg::terrain_leaf_states::seed_if_unprepared` initializes a supplied q32 state view before error evaluation ([issue #110](https://github.com/djhenry/eqoxide_asset_server/issues/110)). It preserves nonzero prepared views and reserved state bytes, clears unprepared active states, and seeds leaf omissions and immediate-parent requests from quad flags. An explicitly absent flag view still clears states; it is not a metadata fallback. Tests cover flag precedence, unrelated bits and asymmetric leaf-to-quad mapping. The helper does not mark a view prepared, propagate further splits, evaluate errors, admit source datasets or enable an output route.

**Conditional split-preparation stage:** `eqg::terrain_split_stage::prepare_splits_53rz` composes all-view leaf seeding, context-ordered internal error refinement and prepared-marker normalization ([issue #112](https://github.com/djhenry/eqoxide_asset_server/issues/112)). New splits can update present cached neighbors without target-parent propagation or a repeated closure. Tolerance controls are selected once per unprepared source, and only used controls/comparison samples require finite values. A bounded temporary state copy makes refusal atomic without heap allocation. This remains a conditional finite 53-bit/toward-zero value model: it does not certify the active native arithmetic mode, source admission or cache history, run the separate dependency sweep, emit a terrain surface or activate any output/query route.

**Conditional emission phase:** `eqg::terrain_emission::emit_53rz` returns ordered full-grid triangle indices and applies interleaved current-working-height midpoint stores ([issue #114](https://github.com/djhenry/eqoxide_asset_server/issues/114)). The bounded, allocation-free result supports arbitrary raw states without assuming the usual 2048-triangle limit; such states can produce overlapping geometry. Only used midpoint endpoints must be finite, and refusal leaves caller heights unchanged. The phase reuses conditional 53-bit/toward-zero arithmetic including destination rounding, but does not establish source admission, cache history, a complete prepared surface or the active native arithmetic mode. No bake or query route is enabled.

**Conditional self-update transaction:** `eqg::terrain_preparation::prepare_self_53rz` composes split preparation, the dependency sweep, self emission and current diagonal reconstruction ([issue #116](https://github.com/djhenry/eqoxide_asset_server/issues/116)). Success commits all present split states/markers and only self heights/flags; typed refusal commits nothing. Diagonal reconstruction preserves low flag bits and replaces 0x80 from the opaque emission's negative diagonal edges, even clearing stale bits for empty output. The bounded, allocation-free helper still runs emission for prepared self views. It models supplied contexts under conditional arithmetic and does not establish source membership, project seam/cache scheduling, full surface equivalence, native control-mode persistence or a bake/query route.

**Conditional whole-load diagnostic:** `eqg::terrain_initial_load::prepare_initial_load_53rz` prepares a complete caller-supplied q32 set with fresh working buffers, a complete ordered seam pass, then ordered updates over persistent shared state ([issue #118](https://github.com/djhenry/eqoxide_asset_server/issues/118)). Unique signed coordinate pairs allow sparse membership and scalar-hash collisions; duplicates and coordinates outside the bounded diagnostic domain are refused. Fallible reservations and explicit tile/actual-triangle budgets prevent partial output. Owned snapshots retain each update's ordered indices and the final working heights, current flags and cache state before optional cleanup. Source completeness, provider binding, native arithmetic-control persistence, materials, GLB conversion and gameplay acceptance remain separate requirements; no output route is activated.

**Explicit terrain-source diagnostic:** `eqg::terrain_source::prepare_explicit_project_53rz` binds supplied project bytes to an exact named `NAME.dat` provider, uses the composed raw readers and prepares every counted q32 tile ([issue #120](https://github.com/djhenry/eqoxide_asset_server/issues/120)). Selected effective fields with offsets/defaults, full source identities and uninterpreted records remain available. Strict metadata, finite-height, suffix and resource-budget refusals precede success; unsupported data never becomes an absent neighbor. The first unit domain admits exact positive integer-valued decimal units, including `5.00`, without approximating conversion. The dependency pin composes the still-pending [project reader](https://github.com/djhenry/libeq/pull/18) and [DAT reader](https://github.com/djhenry/libeq/pull/20) on a feature branch. Source/provider selection, world-coordinate and surface conformance, materials, common GLB output and gameplay remain separate gates; no publication or query route changes.

**Files:** Add `src/eqg/terrain.rs`, `src/eqg/material.rs`, and `src/eqg/object_group.rs`; extend `src/eqg/regions.rs`, `src/zone_scene.rs`, and build dispatch; add `tests/eqg_terrain.rs` and `tests/eqg_object_groups.rs`. The conditional arithmetic prerequisite uses `src/eqg/terrain_arithmetic.rs` and `tests/eqg_terrain_arithmetic.rs`.

**Conditional arithmetic prerequisite:** `eqg::terrain_arithmetic` models finite-input midpoint and deviation operations with 53-bit significand rounding toward zero ([issue #106](https://github.com/djhenry/eqoxide_asset_server/issues/106)). The allocation-free integer implementation preserves intermediate rounding and signed zeros without changing the host floating-point mode; nonfinite operands return explicit errors. This is a value-only conditional model, not proof of the arithmetic mode active at every native terrain entry. It selects no bake profile, admits no source dataset and activates no output or query route.

**Dependencies:** M1 resource resolution, M2 shared scene/export infrastructure, and M3 publication contracts.

The [initial-load terrain preparation candidate](eqg-terrain-preparation-design.md), tracked in [issue #100](https://github.com/djhenry/eqoxide_asset_server/issues/100), separates raw DAT decoding from the working surface supplied to native collision. It defines the remaining bake-side proof gates without assuming a runtime client capability is necessary.

The [q16 collision inspector](eqg-terrain-preparation-design.md#terrain-collision-inspection-glb) exports the conditional working heights with the current per-quad holes and diagonals to the common collision GLB. Its optional passes add candidates from local rigid DAT section A placements and section D TOG children. Actor activity, regions, component pairing and native gameplay acceptance remain open.

- [x] Implement the finite-input, value-only conditional 53-bit toward-zero arithmetic prerequisite in issue #106; native arithmetic-mode verification and bake-profile selection remain separate gates.
- [ ] Parse project metadata including project name, bounds, units per vertex, quads per tile, coverage/layer sizes, and version.
- [ ] Contribute reusable project/DAT parsing to `libeq_eqg`; keep project resource resolution and terrain rendering policy in this repository.
- [ ] Resolve DAT resources by project references. Distinguish terrain data from auxiliary files such as water and exclusion data.
- [ ] Complete the [initial-load preparation proof gates](eqg-terrain-preparation-design.md#proof-required-before-a-geometry-bake) in issue #100, including native membership, effective controls, numerical/store behavior, corner donors and independent native-output fixtures.
- [ ] Establish supported terrain versions and decode each with explicit layout gates. Determine [topology, seam handling, holes, and collision bits](eqg-terrain-preparation-design.md#proof-required-before-a-geometry-bake) before meshing; the preparation proof checklist must also be complete.
- [ ] Preserve terrain layer, coverage, blending, repeat, detail, and normal-map properties as editable inputs. Follow the [standard glTF material policy](shared-material-policy-design.md): target editable PBR surface inputs and shared runtime lighting; validate direct mappings, documented modern defaults and deterministic layer baking against quality/playability/resource limits. Preserve legacy lighting separately; keep unresolved required features unsupported. No required engine-specific visual material extension is the default.
- [ ] Load object groups only through verified inclusion rules. Detect dependency cycles, compose transforms, and test that resources are not appended twice.
- [ ] Resolve the inclusion rule for TOG resources associated with binary zones and enable those dependencies through the same resolver when verified.
- [ ] Convert water data using established semantics and the M3 region contract.
- [ ] Bake Arcstone and Feerrott2; test Old Commons descriptor precedence and mixed-case project-name references.
- [ ] Run live acceptance for seams, terrain holes, object collision, water boundaries, and zone transitions.

The static base-color compositor accepts color samples and linear coverage
on a shared grid. It applies overlays in the supplied order in linear light,
then writes an opaque sRGB PNG for a standard glTF PBR material. Its
resampling entry point also aligns coverage and color planes at the centers
of their edge texels. It interpolates linear coverage before the blend,
preserving fractional weights. The terrain adapter will bind this texture
with a half-texel inset so that adjoining tiles sample their edge texels.

A packed v21 archive survey supports row-major coverage in its source XY
frame. Some neighboring authored masks disagree at the edge even with
that alignment. The native texture upload path contains neighbor edge
averaging, so a terrain preview needs a seam check in addition to correct
orientation. The same survey found a two-layer base ecosystem on every
tile. The adapter must account for height and slope coverage inside an
ecosystem before applying the ordered DAT overlays, and must resolve the
cover, detail, and normal inputs before packaging the result.

**Acceptance:** Representative text-project zones publish usable terrain without cracks, filled holes, duplicated objects, or false region results. Required unsupported versions and dependencies block publication with actionable diagnostics.

### M5 — Corpus validation and rollout

**Files:** Add a reproducible inventory/validation command or script under `scripts/`; extend `tests/build_zones.rs`, `tests/build_cli.rs`, and `tests/http_api.rs`; document operation and supported formats in `README.md`.

**Dependencies:** M1–M4. Binary-family rollout may happen earlier after M3 if unsupported text projects remain explicitly reported.

- [ ] Run inventory and staged conversion across the supplied corpus; report source/version coverage and every remaining failure.
- [ ] Validate GLB references, finite coordinates, geometry bounds, placement accounting, required textures, collision semantics, region availability, and repeat-bake determinism.
- [ ] Check repeated instances do not multiply stored geometry unnecessarily and record bake time, output size, and peak-memory observations for large zones.
- [ ] Exercise failure publication paths, stale-staging protection, last-good preservation, and client compatibility.
- [ ] Run representative WLD and boat regressions to verify existing formats remain functional.
- [ ] Publish the operator coverage report and supported-format matrix; separate unsupported required behavior from documented visual approximations.
- [ ] Close #51 only when its intended zone coverage and delivery behavior are verified, with remaining work explicitly tracked rather than silently skipped.

**Acceptance:** Every discovered source has a reproducible outcome. Enabled zones meet geometry and gameplay acceptance; unsupported inputs are visible. A full bake cannot imply complete coverage merely because some zones succeeded.

## 5. Research gates

| Question | Blocks | Required evidence |
| --- | --- | --- |
| Loose/internal descriptor, archive-provider, and S3D/EQG precedence | M1 source selection | Native behavior and conflicting-resource fixtures, including Old Commons |
| TER/MOD vertex layouts for each supported version | M2 parsing | Version-specific fixtures and boundary-consumption checks |
| ZON rotation units/order, coordinate axes, and v2 trailing-array semantics | M2 complete scene support | Independent transformed-point checks and full record accounting |
| Triangle flags, terrain holes, and collision-hull selection | M3/M4 gameplay | Fixtures separating visible-passable and invisible-solid geometry |
| TOG inclusion and group composition | M2 completeness where referenced; M4 groups | Dependency and duplicate-placement checks |
| Water sheets versus volumes and region/zone-line meanings | M3/M4 regions | Inside/outside/boundary queries with independent expected results |
| Material layer ordering, coverage sampling, and repeat factors | M4 appearance | Representative texture-composition comparisons |

Unresolved semantics are implementation gates, not permission to guess a bit mapping or report a partial bake as complete. Native-format findings may be recorded generically as verified against the native RoF2 client; keep private investigation material outside public project files.

## 6. Validation and execution policy

- Use synthetic fixtures for ordinary CI. Native corpus tests take an explicitly supplied asset directory and do not distribute game assets.
- A requested corpus-validation run must fail when required fixtures are unavailable; it must not silently skip and report success.
- Add focused regression tests that discriminate the incorrect behavior, including fixed-stride v2 parsing, bad provider selection, filled terrain holes, and duplicate object collision.
- Use independent expected coordinates and region/collision queries rather than round-tripping the same parser assumptions.
- Run the relevant test targets for each milestone, then integration and live acceptance when it changes observable zone behavior. Capture evidence before marking checkboxes complete.
- Keep project-wide Rust test coverage green. Run the repository's documentation/public-detail check for tracked documentation and inspect new untracked documents explicitly before commit.
- Do not assign calendar estimates until the research gates and corpus failure distribution are measured.

## 7. Completion checklist

- [ ] Discovery covers loose and internal descriptors with deterministic selection.
- [ ] Binary EQGZ v1/v2 and observed EQGT versions have explicit tested support.
- [ ] Crescent loads through the asset server and passes gameplay acceptance.
- [ ] EQTZP/DAT zones have tested topology, materials, dependencies, and regions.
- [ ] Collision and region contracts are understood by the consuming client.
- [ ] Door geometry and runtime behavior are validated.
- [ ] Unsupported, failed, approximate, and complete outcomes remain distinguishable.
- [ ] Publication cannot expose stale or incomplete output as a successful replacement.
- [ ] Full-corpus coverage is reported with reproducible inputs and methods.
- [ ] Existing WLD zones and EQG boats retain their verified behavior.
