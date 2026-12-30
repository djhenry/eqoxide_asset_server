# Tiled terrain: native initial-load preparation candidate

This proposal follows [issue #100](https://github.com/djhenry/eqoxide_asset_server/issues/100) within [M4](eqg-zone-support-project-plan.md#m4--eqtzpdat-terrain-and-materials). It specifies the next proof target, not an implemented or certified terrain bake. Source-specific preparation stays in the asset server; visual and collision outputs continue to use the common GLB contracts.

## Source findings and evidence limits

The pinned `libeq_eqg` readers for [EQTZP metadata](https://github.com/djhenry/libeq/pull/18) and [packed DAT v20](https://github.com/djhenry/libeq/pull/20) preserve source bytes and record boundaries. The conditional inspection profile prepares every counted tile. Native membership, resource precedence and gameplay collision still require evidence. A later proof must bind its selected reader revision and exact fixture bytes, including expected record boundaries. Recheck those fixtures after a reader change, and refuse unsupported readers or framing rules.

The following preparation facts were checked against the native RoF2 client through source inspection. They are not captured native-run results or certification of a whole tile set. Detailed provenance is retained privately; public documentation does not reproduce internal symbols, addresses, tooling paths, excerpts or game assets. The independent native-output fixtures required for admission are still outstanding:

| Boundary | Established behavior | What does not follow |
|---|---|---|
| Segment-collision provider | Supplies working heights and current quad flags | Untouched DAT heights and stored diagonal bits are not a sufficient preparation specification |
| Load traversal | Creates concrete tiles, then performs an ascending-x/ascending-y seam pass followed by an update pass in that order | Sorting an arbitrary selected subset is not proof of matching loader membership |
| Seam operation | Copies an available east neighbor's working first column to the current last column, then an available north neighbor's working first row to the current last row; absent lookups are skipped | A direct northeast copy, dense rectangular membership, averaging or universal raw-height corner ownership does not follow |
| Hierarchical refinement | Flags or child requests can force splitting. Otherwise, for finite comparison operands, the error test requests a split only when deviation exceeds tolerance; equality alone does not request one | Zero tolerance does not guarantee a fully split topology |
| Index representation | Full-grid indexing shares the same refinement passes as compact indexing | Full-grid indexing is not a maximum-detail override |
| Initial controls | Ordinary project loading explicitly reinitializes global tolerance to `1.0` before loading tiles; fresh tile override state selects that global value | Transitive resource-callback effects and later quality-setting behavior remain unverified |

Emission scans internal nodes in ascending index order, processing the first tree and then the second at each index. A split node emits a retained unsplit odd child before a retained unsplit even child, in each child's stored corner order. Unsplit internal nodes still write working midpoint heights even when a coarser ancestor covers them. Replacing that scan with recursive traversal or skipping covered descendants is not established as equivalent.

Preparation can interpolate unused working midpoint heights and regenerate diagonal bits from emitted triangles. Different raw and working buffers do not by themselves prove different final surfaces: interpolated points might lie on the same emitted surface. Exact equivalence remains unproved.

Confirmed preparation paths include the initial load and a raw-height reset/edit path. Camera-, frame- or gameplay-triggered changes have not been established. Mutable buffers and an unrestricted tolerance setter are not sufficient evidence that the client needs runtime terrain preparation. A faithful fixed load snapshot may satisfy the intended bake architecture.

## Candidate to prove

The ordinary native packed-load path derives its DAT request from the parsed project `NAME` plus `.dat`, rather than substituting the descriptor stem. Namespace selection, loose/archive precedence and malformed-name admission remain separate producer policies; a resource-name observation does not establish those policies.

Target the actual initial-load preparation first, without forcing detail or changing authored flags:

1. Admit only a tile set whose concrete native membership and coordinate rules have been established for the profile, with bounded counts and explicit selected-resource identities. Those rules remain a proof gate: decoding every counted DAT record or sorting an arbitrary subset does not by itself establish native membership. Start with packed DAT v20 and `q = 32` as the limited geometry proof target; the broader dimensions accepted by the raw parser do not imply geometry-profile support.
2. Initialize working heights from raw heights and preserve initial quad flags. Distinguish a genuinely absent native neighbor from unavailable required input. If a tile/resource required by the admitted membership is missing, truncated, ambiguous or unsupported, refuse the whole geometry bake without partial publication. An unresolved membership decision also prevents profile admission. Do not impose a dense rectangle or require all east/north/northeast neighbors: the native seam operation skips absent lookups.
3. Reproduce the complete ordered seam pass before the ordered preparation pass with self/east/north/northeast contexts, cached split state and dependency propagation. Copy east first and north second from the donors' working buffers at the instant of each read. With grid indexing `[y][x]` and `q = 32`, north writes the final self corner `[q][q]` from its `[0][q]` if present; otherwise an east copy leaves its `[q][0]` there, or the prior self corner remains if neither is present. There is no separate northeast fetch in this seam operation. Under distinct, non-overflowing coordinates, nonaliasing tile views and no intervening mutation, the ascending-X/ascending-Y schedule visits those donors later; this is not universal raw-height ownership. Native corner fixtures must bind the actual donor contents, scheduling and relevant callbacks.
4. Treat `1.0` as the verified outer-load reset value, not a certified effective tolerance at comparison time. A profile may use it as the effective value only after proving that intervening callbacks, providers or quality actions preserve it for the admitted configuration. Otherwise establish the actual effective controls and their scope, or refuse the unsupported profile. Constructor defaults and the reset alone do not close this gate.
5. Reproduce the hierarchy, emission, working-height stores and diagonal regeneration with an explicit numerical contract. Require bit-exact expected working-height stores, emitted index/corner order and flags against independently captured native outputs for the admitted profile, including threshold ties and nearby rounding cases. Bind the effective arithmetic controls and store boundaries; do not replace wide intermediates with a sequence of `f32` operations. Capture the render and prepared collision streams and compare their surfaces separately.
6. Convert verified results into the common coordinate basis once while preserving explicitly identified source query-unit frames, component roles and visual/collision pairing. A frame declaration identifies the supplied units; it does not certify universal EverQuest units or native-query agreement. Separate geometry is permitted if the proof requires it; sharing geometry requires evidence.

This candidate neither selects a deliberately forced full-detail policy nor introduces a runtime client capability. Source-specific hierarchy and seam rules belong in the bake. Future enhanced legacy content may use any resulting source-independent capability under the same contract.

## Proof required before a geometry bake

- Verify exact hierarchy neighbor links, emitted corner ordering, holes and dependency propagation, including missing outer neighbors and repeated preparation state.
- Verify loader tile membership, source-order versus preparation-order rules, duplicate coordinates and incomplete input refusal. Establish the geometry dimension domain rather than inferring it from the raw parser. Distinguish admitted absent neighbors from missing required records/resources; uncertainty must refuse admission rather than manufacture boundary heights or a partial surface.
- Freeze asymmetric east/north/northeast corner fixtures, including east-only, north-only, neither and differing donor borders. Verify the second copy's actual donor contents and the full-pass schedule; a geographic corner-owner rule or an isolated seam-function test is not enough.
- Verify floating-point evaluation, ambient precision/rounding controls and stored-value boundaries. The error calculation has no intermediate `f32` store between endpoint addition, halving, midpoint subtraction and comparison. Wider operations may still round at their active precision; the missing binary32 store is not an exact-real arithmetic promise. Finite `f32` inputs therefore do not establish that rounding each operation to `f32` is equivalent. Bind the actual arithmetic state before certifying threshold behavior.
- Verify remaining intervening callback/quality effects and mode-specific height-buffer selection. The explicit load-time reset does not certify a universal active profile or rule out later changes.
- Freeze independent expected prepared heights, indices and flags for asymmetric noncoplanar fixtures, exact-threshold ties, holes, forced-detail source bits, mismatched shared borders and corner cases. Include resource/work limits and explicit unsupported inputs. Record exact input bytes or their reproducible identity, selected reader revision, control/configuration capture and bit-exact expected outputs. A mathematical arithmetic oracle or a passing synthetic model alone is not native-output acceptance.
- Compare render and collision surfaces and preserve any verified difference in their respective common components. Test winding after basis conversion; decoding success is not a query or movement certificate.

A next implementation plan should name the complete preparation profile, its input membership, numerical rules and independent oracle. It should not substitute a uniform diagonal, shortest-edge heuristic, raw stored diagonal or altered tolerance when proof is missing. Native behavior for unverified inputs remains unavailable, rather than becoming a successful-looking guessed surface.

## Scope and consequences

No new GLB schema, manifest requirement, producer route, dependency pin, material approximation, collision operation or gameplay activation is proposed here. Existing [visual](static-visual-contract.md) and [collision](static-collision-contract.md) contracts remain the output boundary. Reader/capability requirements must be reviewed if a later implementation actually adds one.

The additional cost is bake-side hierarchy, neighbor-state and numerical verification. Runtime terrain work is only a contingency if a required surface-changing runtime dependency is later demonstrated. A deliberately forced-detail policy or a source-height inspection approximation would be a separate fidelity choice to explain before adoption. The material/lighting scope decision remains independent.

This proposal enables neither production publication nor a native-query certificate. Raw readers and a plausible visual preview do not close M4; representative source, geometry, delivery and gameplay acceptance remain separate gates.

## Archive inspection

Run `cargo run --locked --example eqg_terrain_inspect -- --descriptor-member MEMBER.zon ARCHIVE.eqg`
to inspect one explicitly selected, trusted local EQG archive. The selector matches the
descriptor member with ASCII case folding. The DAT must appear in that archive
with the exact spelling specified by the project's `*NAME` followed by `.dat`.
The archive reader rejects ambiguous ASCII case matches and applies its bounded
PFS directory and member checks. Preparation applies the existing project, DAT,
tile and triangle limits.

A successful run writes one JSON record with source hashes, parsed project
settings, counts and signed tile coordinate bounds. The prepared geometry
SHA-256 covers the tile coordinates, height bits, flags and emitted triangle
indices in preparation order. It helps compare two runs of this inspection
profile. The report records readiness as unevaluated. World placement,
rendering, collision and native-client equivalence require separate validation.

The default profile, `q32-v20`, pairs a 32-quad project with a packed DAT
version 20. It admits project version 1 and project version 4. Version 4
requires finite, ordered authored extents containing the horizontal tile
envelopes. For 16-quad projects with project version 4, select
`--profile q16-v20` or `--profile q16-v21` according to the packed DAT
version. The reader checks the project and DAT versions separately. The
q16-v20 inspection reports the prepared terrain geometry and source
identity.

Use `--profile q32-v21` for a version 4 q32 project with packed DAT v21.
The reader consumes the v21 tile extension and applies the same q32
preparation to the common grids and quad flags. The inspector reports
the counted and prepared tiles under a separate q32-v21 schema.

The q16 source-world
XY report covers every tile envelope, including holes and gaps. Tile width,
the biased integer tile lattice and the horizontal extents are checked before
reporting integer coordinates. The report has a distinct schema and source
and geometry digest domains. Counts of marked rectangles and authored holes
describe the source input. Tile extension words and layer records remain
available through the borrowed source reader.

`eqg_terrain_preview` accepts `q32-v20`, `q32-v21`, and both q16 profiles. It
defaults to q16-v21. The q32 profile bakes terrain and its materials
using the authored height grid and prepared triangle indices. It
preserves holes and accepts the same region, texture and normal-map
options. Regional q32-v20 previews accept direct and grouped placements.
Water-sheet flags require a q16 profile.
The `q32-v21` preview exports terrain for explicit tile bounds, using
authored heights and the prepared triangle stream. The
`eqg_q32_scene_package --profile q32-v21` command pairs whole-project
visuals and collision, with optional direct and group placements.
The q16-v20 bake supports named Water.dat sheets and uses the shared q16
terrain preparation, material and placement paths. The
`--include-water-sheets` option requires the v21 tile rectangle extension.

For larger q16-v20, q16-v21 and q32-v20 projects, use
`--partition-whole-project` to export one
editable GLB. The bake uses disjoint terrain batches with a one-tile
neighbor halo to preserve the same boundary samples as a regional bake.
Direct and group placements, when requested, use the full DAT bounds and
share meshes and textures across batches. Water sheets also use those bounds.
This uses the same GLB material and geometry contract as the regional preview.

```sh
cargo run --locked --example eqg_terrain_preview -- \
  --profile q32-v20 --descriptor-member MEMBER.zon \
  --partition-whole-project --texture-side 48 --include-direct-models \
  ARCHIVE.eqg OUTPUT.glb
```

This mode uses per-tile textures. The aggregate limits are 1,024 visible
tiles and 1,048,576 texture sample sites. The regional work limits apply
to each batch. Arcstone and Feerrott2 fit at texture side 48.
Steppes fits at side 32 with direct models, group children and named
water. If the sample budget is exceeded, choose a smaller texture side.
The exporter checks the 128 MiB GLB size limit before replacing the
output. The JSON report lists the batch bounds, and its boundary
counters sum the per-batch diagnostics. A boundary shared by batches
can contribute to both counts. This command produces an offline visual
preview.

### Water-sheet source inspection

```sh
cargo run --locked --example eqg_terrain_inspect -- \
  --profile q16-v21 --water-sheets --descriptor-member MEMBER.zon ARCHIVE.eqg
```

The packed v21 loader creates a rendered water sheet for each nonzero
extension marker. The four payload words are binary32 values in the
order X minimum, X maximum, Y minimum and Y maximum. They offset the
tile's world XY origin. The preceding common word is the surface Z in
source-world units. The extension word selects a water material ID.

The report lists the sheets in DAT order and includes each tile, its
source byte offset, the exact marker, material ID and local and world
bounds. Coordinates use the same tile lattice as terrain. The diagnostic
requires finite heights and strictly ordered bounds before and after
binary32 world conversion. It retains bounds that extend beyond their
containing tile. If the archive has a `Water.dat` member, the report
records its spelling, byte length and SHA-256.

Add `--bind-water-catalog` to read the archived catalog and inspect material
bindings in a separate report schema. The packed loader looks up `Water.dat`
in the selected zone archive. Each tile material ID selects the first
catalog definition with that ID. The report preserves all definitions and
their catalog byte offsets, and counts tiles per ID. A null binding offset
indicates a missing definition. The native client can create a default
material in that case, so inspection preserves the miss for the bake to
handle explicitly.

The report retains the named sheets in catalog order with their authored
bounds and inline surface parameters. It requires ordered bounds, finite
decimal values, and each observed surface property exactly once per entry.
Texture paths are reported as written.

### Water visual preview

Add `--include-water-sheets` to `eqg_terrain_preview` to include marked tiles
in the selected region. Each emits an independently sortable rectangle at its
source-world height, using the usual GLB basis. The option shares one editable
glTF metallic-roughness material per resolved ID. It averages the two linear
water color factors, multiplies the averaged alpha by 0.55, and uses metallic
0 and roughness 0.2 with double-sided BLEND. These are static preview choices.
The renderer uses the shared HDR transparency profile.

Use `--include-named-water-sheets` to include the archive's named Water.dat
rectangles. It works on its own or with `--include-water-sheets`. Named
rectangles use the authored source-world XY and Z and their inline materials.
Each rectangle is intersected with the selected tile envelope. The report
lists the emitted named sheets in catalog order with their byte offsets and
clipped bounds, and includes them in the total sheet and triangle counts.

A wet selection requires an archive-local catalog and a matching index for
each emitted sheet. This preview reports the catalog identity, sheet and
triangle counts, and material IDs.

The preview can also embed editable glTF RGB normal textures. Supply each
used Water.dat reference with a repeatable
`--water-normal-map REFERENCE=FILE.dds`. Reference matching uses the full
catalog string with ASCII case and slash normalization. The file comes from
the explicit binding. If any used normal reference lacks a binding, the
textured bake fails with the reference in the error.

The static UV approximation uses `UVSCALE` repeats per source tile width,
anchored in world XY. Neighboring sheets with the same scale share texture
phase. DDS rows retain their order, alpha is discarded, and the shared glTF
normal texture is sampled as linear RGB. Set `--water-normal-map-y` to
`increasing-v` to flip green for source normals oriented that way. The
default is `decreasing-v`. The report and bake revision record the orientation
and digests of the used DDS inputs. The untextured preview keeps its original
UVs and output format. Animated ripples and swimming volumes remain separate
work.

### Terrain collision inspection GLB

```sh
cargo run --locked --example eqg_terrain_collision -- \
  --descriptor-member MEMBER.zon ARCHIVE.eqg terrain-collision.glb
```

The command defaults to `--profile q16-v21`. For packed DAT v20, select
`q16-v20`, `q32-v20`, or `q32-v21` according to the project's tile size
and packed DAT version. The q32-v21 command covers the full prepared
terrain. All profiles
use the geometry-only archive binding and conditional initial-load
preparation. The report and bake revision identify the selected input
profile. The q32 collision profile uses working elevations for terrain
inspection. Its visual preview uses the authored height grid.
It walks every prepared tile in that project. Within each tile it uses the
working height grid and current quad flags. Bit `0x01` skips a hole. For
each other quad, bit `0x80` chooses the diagonal from (x+1, y) to
(x, y+1). A clear bit selects (x, y) to (x+1, y+1). These are the inputs
and choices observed in the native terrain segment leaf. Two triangles per
retained quad can yield a larger mesh than the coarse visual emission.

Each nonempty tile is an identity instance in source-world query units.
The triangles face up in server geometry axes. The shared collision
writer handles the glTF basis and emits the existing
[`BothFaces` inspection policy and source-frame declaration](static-collision-contract.md).
The JSON report lists source identities, the number of emitted collision
tiles and triangles, and how
many retained quads selected the negative diagonal. A nonempty project
of all-hole tiles produces a valid known-empty artifact. A project
with zero tile records is refused. The writer atomically replaces the
output only after validation.

Add `--include-direct-models` to include local rigid EQGM v3 candidates
referenced by DAT section A. Each model uses its original local positions
and shared indexed mesh. Each placement keeps its own rest-pose
transform and scale. The selected geometry uses the same low-bit
filter as the [binary EQG inspection profile](eqg-static-collision.md).
Materials, textures and shading normals do not determine membership.
The report counts faces excluded by the flag and faces with exactly
zero area in source positions, per model. A model with no retained
triangles has a report entry and no collision instance. Missing
providers, unsupported models or transforms, and a retained face
that collapses in the writer's world-frame precision checks refuse
the requested bake. This option has a distinct bake revision that
includes the archive identity.

Add `--preserve-local-triangles` to select the shared
[local-triangle profile](static-collision-contract.md#inputs-and-coordinates).
It keeps faces whose local area is valid and whose translated vertices would
collapse in binary32. It still refuses invalid geometry or coordinates outside
finite world bounds. This profile changes bake identity and requires an updated
decoder. It can be combined with `--include-direct-models` for the affected
Blacksail and Buried Sea placements. The flag also accepts a terrain-only
bake and declares the same reader requirement in that case.

For either q16 profile, add `--include-object-groups` to select rigid children of local TOG
definitions referenced by DAT section D. This works independently of
`--include-direct-models`. The bake uses each TOG object's name to bind a
local EQGM model and applies its composed rest-pose transform. Direct and
group placements share one mesh per distinct model. The group option
uses the legacy world profile by default and also accepts
`--preserve-local-triangles`. The `object_groups`
report counts groups and accounts for each child's model, including
children with no retained triangles. The supported TOG file role is
`LIT`, whose optional file supplies lighting. Missing definitions,
missing child models and unsupported file roles fail the group bake.

The artifact supports standalone inspection. Terrain rectangle semantics,
water, volumes and dynamic actors remain outside this extraction. The
conditional height snapshot, local model selection, rest poses and shared
both-face policy still need native-runtime comparison. The command writes
no package descriptor.

### Placement source inspection

Add `--placement-sources` with either terrain profile for a read-only
report of the four counted DAT sections after terrain layers. Section A names
are checked as `NAME.mod` candidates and section D names as
`NAME.tog` candidates. The report counts each original spelling and
reports the exact member name when the selected archive has a unique
ASCII-case-insensitive match. Non-UTF-8 names are represented as byte
arrays. Unresolved candidates have a null member.

The report reads each referenced local TOG definition once. It counts
object blocks and lists the original pairs of `*FILE` operands, their
occurrence counts, and any exact local member for the second operand.
TOG input is bounded to 1 MiB per file and 16 MiB in total. A referenced
definition with unsupported syntax gives a contextual error. Sections
B and C contribute record counts. Transform composition, cross-archive
provider precedence, and placement and collision output are separate
implementation steps.

Add `--direct-placements` to inspect the section A rest-pose
transforms. Each row records its DAT offset, containing tile, packed
anchor, two original names, final source byte, and local model
candidate. Source-world X and Y come from the packed anchor minus
100000, multiplied by tile width, plus the stored local offsets.
The fifth word supplies elevation in source-world Z. The offsets
may extend beyond their containing tile.

The report lists a column-major matrix from the actor's local frame
to Z-up source world. It applies uniform scale, then the rotation
`Rz(rz) * Ry(-ry) * Rx(rx)`, then translation. The angles in the
report are raw degrees. The inspection uses continuous trigonometry
and zero runtime angular offsets. Non-finite transforms, overflowing
anchor offsets, and scales outside the positive uniform profile give
an error with tile and DAT offset. Applying the actor matrix to
stored model vertices, composing TOG children, and exporting placed
models are separate steps.

Add `--group-placements` to inspect section D and the local TOG objects
in either packed DAT profile. The report preserves DAT and TOG order,
deduplicates TOG definitions, and lists the original file operands.
A group without a local definition retains its DAT transform and has
no child transforms. File matches are archive-local candidates. Native
actor lookup can also depend on the TOG object name and additional
providers.

The group anchor and local XYZ give the source-world origin. To
place a child, the native initial transform rotates the child offset
using the parent's 512-step table angles, scales that offset, and adds
the group origin. The final DAT word is an additional Z displacement
in group-scale units. Child orientation uses the componentwise sum of
the parent and child Euler angles. The report uses the same continuous
actor rotation approximation as `--direct-placements` for this
orientation and reports the product of the parent and child scales.

The inspection profile requires finite numbers and positive uniform
group scale. It describes candidate child rest poses from the local
files. The visual bake below adds model selection for a rigid local
subset.

### Material source inspection

Use `--materials` with `q32-v20`, `q16-v20`, or `q16-v21` to bind
the DAT layers to the same archive's ecosystem definitions.
The report includes the original geometry report, a catalog of referenced
ecosystems and the ordered catalog indices for each tile. The first
tile layer supplies the base ecosystem. Later entries record the source
coverage grid size. Lookups use the archive's unique ASCII
case-insensitive names and report the selected member's spelling.

The supported material profile requires a single texture part per
ecosystem. It records ordered top-level texture layers, explicit cover,
detail and normal DDS members, separate detail and normal repeat counts
and height and slope intervals with their tolerances. It recognizes the
explicit default marker for blend and layering maps. A named blend map
binds a same-archive BMP and its authored softness from 0 to 100.
Named layering maps, child texture layers and missing or duplicate
required data cause refusal. The report validates provider references. Texture decoding,
material weights, mesh UVs and preview rendering are later stages.

### Normal texture source inspection

Add `--normal-sources` to the q16-v21 materials invocation to decode the
distinct bound ECO normal DDS providers. The report lists the DDS format,
dimensions, and decoded RGBA ranges at the base level. It counts blue
samples below the encoded tangent-plane midpoint and XY samples outside
the unit disk for both red/green and alpha/green. The counts use the raw
8-bit grid, including excursions caused by quantization or compression.

These measurements help distinguish candidate encodings on the same
inputs. Channel meaning, axis orientation, and rendering need separate
validation with reference textures. This diagnostic uses the existing
material bindings and shared static DDS decoder.

### Base ecosystem coverage inspection

Add `--base-coverage-grid 64` to the q16 materials invocation to
evaluate a 64-by-64 sample grid for each prepared tile. The grid includes
each tile edge. Sample membership uses the emitted triangles in source XY.
Elevation is interpolated within the triangle. Slope comes from interpolated,
upward area-weighted vertex normals calculated per tile. Samples outside
the emitted triangles remain absent. The earliest emitted triangle supplies
a sample at a shared boundary. The report counts overlapping interiors
and duplicate samples with differing elevations.

For each base ecosystem texture layer, the sample weight multiplies
the height and slope eligibility. Each interval is inclusive and its
tolerance extends it with a linear feather. The report counts nonzero
and partial weights, samples without an eligible base layer, and the
change from rounding the same slope cosine to the nearest thousandth.
This comparison isolates slope quantization on the prepared mesh.

Shared-edge counts compare two independently sampled tiles. Elevation and
slope comparisons use a relative tolerance of 1e-10 with an absolute floor
of 1e-10. For matching base ecosystems the report also counts pairs where
any raw layer weight differs by at least 1/255. The diagnostics inform the
seam treatment before material baking. DAT overlay composition and PBR
texture creation remain downstream stages. Grid sides range from 2 to
256 subject to the archive-wide sample, triangle and layer work limits.

Add `--shared-boundaries` to compare a shared-edge material sampling
policy. The report embeds the original coverage results and adds
reconciled edge counts. At each grid point, present samples on
cardinally adjoining tiles form connected groups. Matching elevations
use the height from the first tile in coordinate order and the normalized
sum of their upward normals. The complete group determines a corner
sample. If any pair of elevations disagrees or any member has ambiguous
geometry, the group retains its original inputs and is counted as
refused. Empty sites stay empty, and isolated samples keep their inputs.

The comparison applies the common height and slope only to material
weight calculations at the outermost texel centers. Evaluating visual
seams also requires checking the surrounding texels, DAT overlay masks,
texture repeat phase and mip filtering in the PBR bake.

### DAT overlay boundary inspection

With the q16 materials invocation, use `--overlay-boundary-grid 64`
to compare DAT overlay weights at 64 samples per adjacent tile edge.
The first and last texel centers of each mask align to its tile edges.
Source X advances through columns and source Y through rows. The same
bilinear resampler used by the base-color compositor reads the masks
in linear space. Masks may have different resolutions.

At each sample the ordered overlays apply over the base ecosystem.
An overlay contributes its sampled coverage times the uncovered share
from later overlays. The base contributes the share left by all the
overlays. The report compares these effective weights by ecosystem
identity, including on tiles with different ordered layer lists.
It counts differences of at least 1/255 and how many occur on tile
pairs with identical layer lists. Samples absent or ambiguous on
either tile are excluded from the weight comparison.

The result measures coverage before texture sampling and before the
internal height and slope weights of each ecosystem are applied.
The bake still needs a color-edge policy for differing weights.

### Diffuse boundary inspection

Add `--diffuse-boundaries` to the overlay boundary invocation to compare
two candidate opaque base colors at the same paired surface samples.
The first uses the cover image alone. The second modulates the cover
with the detail image. Both use the archive's bound DDS providers, with
a shared budget for decoded images. Cover RGB is decoded as sRGB and
sampled once per tile. Detail RGB supplies linear modulation factors
with byte 128 as neutral and uses the authored detail repeats. The
bilinear sampler wraps each image with the same phase on adjoining
tiles. The result uses RGB for the opaque surface.

The first texture of the base ecosystem supplies the background color.
The RoF2 ecosystem texture generator leaves that texture out of the
height and slope mask pass and assigns it the remaining weight. The
preview applies this rule to the base ecosystem for both packed DAT
versions. Later layers composite in order using their eligibility as
opacity. Overlay ecosystems use eligibility for each layer. The DAT
mask scales the combined overlay's coverage once, and any uncovered
portion reveals the color underneath. Blending is in linear light.
The report counts differences between final 8-bit sRGB samples and
records the largest channel difference.

Named blend maps shape the partial eligibility of an ECO layer before
DAT overlays. The diffuse sampler accepts uncompressed 8-bit BMPs
with an identity grayscale palette. It aligns the decoded rows and
columns to the tile and samples them with the coverage resampler. It
uses the authored softness and a threshold derived from the inverse
eligibility. The base coverage diagnostic reports the raw height and
slope eligibility before shaping.

This is a diffuse preview policy for evaluating seams. It measures
colors before normal maps, lighting, mip filtering, and any shared-edge
color treatment. The report embeds the ordered overlay comparison so a
color difference can be considered alongside the source weights.

Add `--filter-detail` to compare detail averaged over one output texel
with the point-sampled detail in the same report. On each minified axis
the filter integrates the area covered by the texel, wrapping across
repeats. At input texel density or above, it uses linear interpolation
on that axis. Both sides of a shared edge have the same detail phase
when they use the same provider and repeats. The report counts paired
samples where filtering raised or lowered the largest channel
difference. The filter has a separate checked memory budget and
charges its sampling work to the diffuse coverage budget.

Add `--shared-diffuse-boundaries` to compare those filtered colors
with the same shared surface inputs used by the base coverage report.
At each compatible edge or corner group the material sampler uses
one height and the normalized sum of the contributing normals.
Missing sites stay absent, and groups with ambiguous surfaces or
incompatible heights retain their independent inputs.

Each tile still uses its own ordered ecosystems, overlay mask samples,
and texture repeats. The report counts the color changes remaining
after sharing and compares them with the independently sampled colors
using the same filter. This isolates terrain eligibility from the
remaining differences in the composed materials.

### Authored texture seam test

The `terrain_texture_seams` integration test writes standard PBR GLBs
for two adjacent tiles. It uses a world-aligned repeating base color,
resamples a lower-resolution overlay mask, and preserves a hole where
the left tile meets the right. One GLB uses a texture per tile. The
other shares a texture across both tiles, with a single texel column
at their common edge. Both use UVs that map the authored sample grid
to texel centers.

With matching overlay samples, both GLBs agree at the edge and on the
adjoining base-level samples. After one CPU downsampling step, the
independent textures disagree at the edge. The shared texture agrees
across the edge and interpolates between the neighboring samples. A
second fixture shows that differing overlay masks can cause an edge
discontinuity even at full resolution. Sharing an edge column requires
a policy for these conflicting samples.

The test decodes the GLB and samples in linear light with bilinear
filtering. It models one mip level using a triangle filter. A terrain
bake still needs to account for chunk boundaries, texture size limits,
and mask or ecosystem changes on adjacent tiles. Renderer validation
needs to cover the mip chain and the effects of minification over those
boundaries.

### Bounded terrain GLB preview

```sh
cargo run --locked --example eqg_terrain_preview -- \
  --descriptor-member MEMBER.zon --min-tile X,Y --max-tile X,Y \
  ARCHIVE.eqg TERRAIN.glb
```

Choose inclusive raw tile coordinates from the q16-v21 archive report,
or replace both tile arguments with `--whole-project` to use the DAT's
tile bounds. Both selections use the same bake and produce the same
artifact for equivalent bounds. The preview uses prepared terrain triangles
and keeps their holes open. A one-tile halo supplies neighboring height
and normal samples for the texture bake. Material resolution covers
the selected visible tiles. Each visible tile gets an
opaque base-color texture with filtered detail, ordered coverage and
UVs inset to the texel centers. Texture samples under holes use nearby
covered colors to support filtering along hole edges.

At shared mesh vertices used by adjoining tiles, the preview averages
their unit normals when the prepared heights agree. The same halo
supplies contributors when a neighboring tile is outside the preview
region. The bake keeps the prepared positions, indices and holes.
Texture filtering at tile borders and edges with different vertex
layouts still need visual checks.

The command exports standard glTF metallic-roughness materials. It
defaults to 64 texels per side and accepts sides from 17 to 512, up to
128 visible tiles and 524,288 texels across the selected region. At
256 texels per side, this budget admits eight tiles. At 512 it admits
two tiles. A larger project can be inspected in bounded regions.
Material and raster work use their existing limits. The
report records the bake revision, emitted geometry, padding and shared
surface counts. When the first base layer supplies coverage beyond its
eligibility, the report counts the affected surface samples as
`base_layer_fill_texels` and the bake revision identifies the policy.
The same composition rule applies to the optional normal texture.
Live acceptance still includes shading across tile
borders, zone objects, collision and water.

Add `--include-direct-models` to include local rigid models referenced
by section A of the selected DAT tiles. Selection uses the tile containing
each record. Its packed anchor, local offset, rotation and scale then
determine the node transform. A model can extend beyond the selected
terrain. Instances share one mesh per archive member. Each model uses
the same glTF world axes and editable lighting as the terrain.

The q16 direct-only profile handles unskinned EQGM v3 with the
`Opaque_MPLBump.fx`, `Opaque_MPLBump2UV.fx` and `Chroma_MPLBasicAT.fx`
material schemas. It uses UV0 diffuse RGBA and packed vertex alpha for
the cutout material. The q16 profiles also accept the exact
`Opaque_MPLBump.fx` form with diffuse, coverage and coverage scale but no
normal property. They accept `Opaque_MaxCB1.fx` with diffuse and normal,
and `Opaque_MaxCBS1.fx` with those textures and finite shininess. These
opaque variants use the same rough nonmetal UV0 material. Coverage and
normal-map operands resolve locally but are left unapplied on models.
This static preview includes section A models. The package command
can also include collision candidates.

The q16 `Opaque_MaxCG1.fx` profile accepts diffuse and glow images with
the same dimensions. The original diffuse is the editable base color.
The bake multiplies their decoded RGB in linear color space and encodes
the product as a 16-bit sRGB emissive texture on UV0. Glow alpha is
unused by the opaque material. The viewer filters the baked product of
the base-level texels, which approximates the source's separately
filtered inputs. Both texture bindings are core glTF. The GLB declares
the existing `pbr-emission-v1` reader capability.

Missing required models and unsupported material or transform data fail
the bake. The report counts unique and instanced triangles separately and
records omitted sentinel and exact zero-area faces. The q32 direct profile uses
the extended material schemas described below for the group profile.
The exact Arcstone and Nektulos variants use the same UV0 PBR. This
includes opaque bump materials with authored coverage and no normal,
plus basic and bump cutouts with the declared fallback and shininess
fields accepted by their respective schemas.
The South Ro palms use the three-property `Chroma_MPLBasicA.fx` form
with diffuse, fallback and shininess. It uses the shared UV0 cutout
material with packed vertex alpha and a 96/255 MASK cutoff.
The South Ro caravan shutter uses `Opaque_MPLBump.fx` with diffuse,
normal, coverage scale and shininess. The existing opaque UV0 material
binds the authored texture references and uses diffuse color.

The q32 `Alpha_MPLBumpAT.fx` variant uses editable, single-sided glTF
BLEND. The bake validates scaled UVs. When the material supplies a
coverage image, its alpha must be opaque across the stored mips. The
three-property form declares diffuse, normal and coverage scale.
Diffuse RGBA and packed vertex alpha supply the standard opacity
product. This approximates native alpha doubling with ordinary blending
and uses the shared PBR lighting policy.

The q32 `Opaque_MPLSB2UV.fx` form with diffuse, normal, coverage and
shininess uses the existing rough opaque UV0 approximation.

The q32 static `Opaque_MaxLava.fx` profile requires both diffuse
operands to name the same archive texture. It verifies opaque alpha
in every stored BC3 level. In the inspected lava shader, this alpha
selects the lit diffuse branch. The bake uses that texture as an
opaque UV0 base color under shared runtime lighting. Slide inputs
are checked for finiteness and the normal member is resolved.
Scrolling and bump sampling are outside the static snapshot.
The report counts material slots using this reduction as
`static_lava_materials`.

Add `--include-object-groups` for the local rigid children of section D
placements in the selected DAT tiles. The bake resolves each TOG
`*NAME` as a local `NAME.mod` member and uses the inspected child
transform. When both placement options are enabled, direct and grouped
instances share a mesh and its material resources. Missing selected TOG
and model providers fail the bake. LIT entries describe source lighting
and are counted as present or missing. The preview uses shared runtime
lighting for both cases.

The group profile accepts the diffuse-and-normal-only form of
`Opaque_MPLBump2UV.fx` and the exact property sets for
`Opaque_MPLSB.fx` and `Opaque_MPLGB.fx`. The latter two use opaque
PBR with UV0 diffuse color and the same rough nonmetal default as the
other rigid opaque models. Coverage, normal sampling and shininess
stay unapplied. `Chroma_MPLBasicA.fx` uses the same UV0 diffuse alpha,
packed vertex alpha and 96/255 MASK cutoff as `Chroma_MPLBasicAT.fx`,
matching their shared native chroma pass. `Alpha_MPLBasicA.fx` and
`Alpha_MPLBasicAT.fx` use single-sided BLEND with a product of
texture and vertex alpha. The standard material omits the native
doubling and clamp.

The group profile reuses the binary EQG `Chroma_MPLBumpAT.fx`
reduction. The exact `Chroma_MPLBumpA.fx` variant uses the same native
chroma pass and validation in q16 group previews. The output is UV0
diffuse with white vertex color carrying
packed alpha and a MASK cutoff of 48/255. The bake requires alpha of
at least 96 at each referenced vertex, finite scaled UVs, and opaque
coverage alpha. Coverage may be a single legacy BC3 DDS level or a
complete mip chain. Every logical texel in the stored chain must be
opaque, including the levels smaller than one block. The q32 placement
profile also accepts legacy BC1 (DXT1) and BC2 (DXT3) with the same
opacity proof.
The South Ro island tower uses the q32 six-property
`Chroma_MPLBumpA.fx` form with diffuse, fallback, normal, coverage,
coverage scale and shininess. It uses the same validated cutout profile.
Coverage RGB, normal and fallback sampling stay unapplied.

`Opaque_MPLBasic.fx` uses editable neutral PBR with a diffuse texture
when its exact one-property form supplies one. `Opaque_MPLRB.fx`
uses the same rough nonmetal approximation with UV0 diffuse. The
bake resolves its declared environment member and leaves native
environment reflection unapplied.

The existing static `Opaque_MaxWaterFall.fx` approximation uses
editable glTF PBR BLEND with roughness 0.2 and the source diffuse
alpha. The bake selects the shared HDR profile for blended
materials. Texture slides and actor animation stay at rest for this
preview. Other TOG FILE roles and unsupported meshes or shaders fail
with source context.

When a model texture is missing from the zone archive, select a local
companion with `--model-texture-archive COMPANION.eqg`. Repeat
`--model-texture-member MEMBER.dds` for each exact texture name the
companion is allowed to supply. Name matching is ASCII-case-insensitive.
A selected name already present in the zone archive is refused. This
option handles texture operands of rigid model materials. Terrain
resources, TOG definitions, and model geometry still come from the
zone archive.

Both input snapshots are verified before the GLB is written. The
report and bake revision record the companion archive digest and
the exact names of the companion texture members used. An unused
selection does not change the revision. The option requires an
explicit companion and member list because different archives may
contain different textures under the same name. Selecting a provider
for a normal map records its source and leaves normal sampling
unapplied in this preview.

For a compatible rectangle, add `--shared-tile-textures`. All tiles
reference one base-color image and, when enabled, one normal image.
The bake uses one texel row or column at each interior edge. The tiles
use the same UVs along that edge, so a viewer sampling the same mip
level reads the same part of the image on both sides.

Every tile in the selected rectangle must have surface triangles, and
its composed color and normal texels must match its neighbors wherever
they overlap, including texels padded under holes. When samples
disagree, bake a smaller compatible rectangle or use the default
per-tile textures to keep those material changes. The report records
the shared image dimensions. Each tile keeps its material and selecting
one of the shared images in Blender shows the complete baked region.

Use `--group-tile-textures` to group a larger or sparse selection.
The baker picks the first unused tile in X-then-Y coordinate order
and chooses the largest compatible rectangle beginning there. It
favors the wider rectangle when areas tie. Each group preserves the
exact bake of every tile it covers.
Missing tiles and mismatched color or normal samples end a rectangle.
The report lists the tile bounds and image dimensions for each group.

At 128 texels per side, a survey of five RoF2 regions found 15 of 18
covered edges agreed on every covered texel. For the 2,248 individual
color samples that agreed, the 95th percentile difference grew to
0.043 in linear RGB after one box-filter mip step with repeat sampling.
Clamping increased that value to 0.061. The shared image avoids
sampling two independent mip chains along its interior edges. The
survey modeled mip filtering on the CPU. The shared eqoxide inspector
currently samples the base image.

For an explicitly selected substitute for a missing cover texture, add
`--cover-map-alias REQUESTED.dds=MEMBER.dds`. The provider must exist
in the selected archive. An alias applies only to the ECO cover-map
role and only when the requested member is absent. The report lists
applied aliases and the bake revision binds those choices.

Use `--normal-map-y decreasing-v` or `--normal-map-y increasing-v` to
include RGB tangent-space normal textures. Choose the direction that
positive green represents in the source DDS. The bake converts to
glTF's decreasing-V convention using the source image's normal
repeat. It uses the base-color bake's footprint filtering policy,
layer eligibility and DAT masks. It averages vectors in tangent space and
normalizes the composed result. The upper-hemisphere RGB profile
requires blue samples of at least 128. DDS alpha is ignored.

Normal and base-color textures share UV0 and use the same donors for
samples under holes. The GLB uses standard `normalTexture` bindings.
The report and revision record the source direction, and the artifact
requires `pbr-normal-texture-v1` for eqoxide inspection. The default
preview emits base color only.

Use `--normal-map-y increasing-v` for RGB detail normals from the RoF2
tiled terrain path inspected for this preview. In that path, the first
texture coordinate's V increases along source +Y, and positive green
tilts a flat surface normal toward +Y. The bake flips green for the
standard glTF normal texture so that the exported surface retains that
direction. Select the flag independently for other sources and for
replacement normal maps. The source trace establishes the direction
for this shader path. In-game lighting and appearance still need
visual review.

Use higher resolutions for close inspection of repeating normal detail.
For one Feerrott2 tile with 12 repeats, baking at 64 texels reduced the
variation in signed tangent XY to an RMS deviation of 0.016. The same
tile at 256 and 512 measured 0.090 and 0.145. Its two source maps
measured 0.220 and 0.313. With these 256×256 source maps, the filter
averages about 49 source texels along each axis at 64 and six at 512.
Scene resolution and viewing distance still affect how much of
that detail is visible.
