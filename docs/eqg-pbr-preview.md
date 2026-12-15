# Binary EQG static PBR preview

The explicit offline `eqg_pbr_zone` example resolves a binary descriptor version 1
or 2 and its selected EQG archive into the common editable glTF PBR profile.
It previews terrain, selected static placements, diffuse alpha cutouts, water
and additive effects for supported source inputs.

```sh
cargo run --locked --offline --example eqg_pbr_zone -- \
  --static-preview --descriptor-file zone.zon zone.eqg preview.glb
cargo run --locked --offline --example eqg_pbr_zone -- \
  --static-preview --inspect --descriptor-member zone.zon zone.eqg
```

Exactly one explicit descriptor selector is required. `--inspect` performs CPU
source inspection and emits JSON without an output artifact. Duplicate, unknown,
conflicting, missing-value, and extra arguments refuse. `--` delimits positional
filenames. Bake output uses the common `ScalarPbrHdrBlendV1` writer and requires a
consumer supporting `pbr-metallic-roughness-blend-v1` and the shared HDR reference
lighting profile.

For the eight-bit PNG authoring workflow, add `--portable-png8` to the preview
command. It uses the common [portable texture preparation](portable-textures.md)
and includes the texture report in the output and bake revision. With `--inspect`,
it performs the preparation and reports `cpu-portable-texture-inspection`.
The default preserves the precision of the resolved textures.

The library entry point is `eqg::pbr_visual::load_eqg_pbr_preview`. Its owned result
contains the scene, recommended scalar material policy and emission bindings, conversion report,
unchanged parsed source, and unique referenced raw texture resources. Materials
are keyed by source mesh and material table ordinal, independently of declared
IDs. Both versions use the same geometry bridge and emit terrain once at
identity. V1 processes placements starting with record zero and also supports a
terrain-only descriptor with zero placements. V2 reserves record zero for terrain
lighting metadata and requires it even for a terrain-only preview. Unassigned and
repeated terrain placements are reported as exclusions. A placement that points
to a null model-table slot refuses.

The static preview accepts finite source normals with lengths from 0.99 to
1.01 and reconstructs exactly zero normals from each surviving face's winding.
Normals outside the writer's unit-length tolerance are normalized in the
visual output and counted in `normalized_normals`. Each reconstructed corner
gets its own vertex, preserving opposite face normals, position, UV0 and
applicable vertex alpha. Lighting records still refer to the source vertex
pools. The public EQG bridge entry points require unit-length source normals
and nondegenerate source triangles.

The preview omits exactly zero-area render faces. The
`excluded_exact_zero_area_faces` report counts coincident stored positions
and axis-collinear triples per source mesh, including sentinel faces.
Sentinel totals include their excluded subset. The `repair` report counts
all omitted render faces of emitted meshes, including those covered by
the narrower report, and records missing source normals and generated
corners. Source geometry stays available for collision and inspection.

Materials used only on omitted faces retain their source rows. The
inventory accounts for the coincident and axis-collinear exclusions.
Preview construction also checks other exactly collinear render faces
before resolving visual bindings and textures.

The exact supported shader names are `Opaque_MPLFull2UV.fx`, `Opaque_MPLBump.fx`,
`Opaque_MPLBump2UV.fx`, `Opaque_MPLGB2UV.fx`, `Opaque_MPLBasic.fx`, `Opaque_MPLSB.fx`,
`Opaque_MaxCB1.fx`,
`Opaque_MaxCBSGE1.fx`, `Opaque_MaxCBSE1.fx`, `Opaque_MaxC1.fx`, `Alpha_MPLBasicA.fx`,
`Opaque_MaxCBSG1.fx`, `Opaque_MaxCBS1.fx`, `Opaque_MaxCG1.fx`, `Chroma_MaxC1.fx`, `Chroma_MaxCB1.fx`,
`Chroma_MPLBasicAT.fx`, `Chroma_MPLBumpAT.fx`, `AddAlpha_MaxC1.fx`, `Alpha_MaxCE1.fx`,
`Opaque_MaxWater.fx`, `Opaque_MaxWaterFall.fx`, `Opaque_OpaqueSModelCB1Max.fx`, and
`Opaque_OpaqueSModelCBGG1Max.fx`.

Water accepts three exact typed property sets. All include diffuse, normal,
Fresnel bias and power, reflection amount and color, and two water colors. The
nine-property set adds the environment texture, the twelve-property set adds
four slide scalars, and the thirteen-property set includes both. Opaque
MPLBasic has the two forms below. Each other family has one exact typed set.
Missing,
extra, duplicate, wrong-kind, and unknown required shader/property semantics
refuse. Unknown unused material semantics remain retained and uninterpreted.
Structural source validity is required globally.

Ordinary materials use white RGBA factors, metallic 0, roughness 1, OPAQUE, and
single sided rendering. `Chroma_MaxC1.fx` and `Chroma_MaxCB1.fx` use MASK at
192/255 with static tint alpha 1. `Opaque_MaxWater.fx` uses preserved diffuse
alpha multiplied once by a material alpha factor of 0.55, metallic 0,
roughness 0.2, BLEND, and
double sided rendering.
These editable water scalars are authored appearance defaults, not physical
measurements or a claim of 55 percent effective pixel opacity. Water motion,
Fresnel, refraction, and environment arithmetic are omitted.

`Opaque_MaxWaterFall.fx` requires kind-2 `e_TextureDiffuse0` and all four
kind-0 slide properties. The fixed-phase preview uses single-sided BLEND,
unit material alpha, metallic 0 and authored roughness 0.2. It samples
diffuse RGBA together on the original UV0. The four slide values stay in
source metadata. Independent color and alpha scrolling stays unapplied.

`Alpha_MPLBasicA.fx` requires one kind-2 `e_TextureDiffuse0` and version-3 mesh
vertices with packed alpha. The single-sided PBR material uses BLEND with
factor alpha 1, preserved diffuse RGBA on UV0, and normalized mesh alpha in
white `COLOR_0`. Standard BLEND uses the product of texture and vertex alpha.
The native material doubles that product and clamps it. This preview leaves
that operation, dynamic tint and prelighting unapplied, so partial opacity
can be lower. The original diffuse alpha stays editable.

`Opaque_MPLBasic.fx` accepts an empty property set or one kind-2
`e_TextureDiffuse0` property. The empty form uses an editable untextured opaque
material with the neutral unit RGBA factor and ordinary scalar PBR defaults.
The diffuse form still requires a valid source image.

`Opaque_MPLBump2UV.fx` and `Opaque_MPLGB2UV.fx` both require exactly the three
kind-2 properties `e_TextureDiffuse0`, `e_TextureNormal0`, and
`e_TextureCoverage0`. Both use the ordinary opaque approximation with diffuse
RGBA on UV0. The resolver preserves UV1 and referenced normal and coverage
bytes as unapplied inputs. The preview omits native normal sampling and the
UV1 coverage texture's effect on color.

`Chroma_MPLBasicAT.fx` requires exactly one kind-2 `e_TextureDiffuse0`
property and version-3 mesh vertices with packed colors. Its single-sided
static MASK uses 96/255 with unity tint and diffuse RGBA on UV0. Its
primitives emit `COLOR_0` with white RGB and normalized source mesh alpha.
The cutoff expresses the doubled-alpha test with static tint alpha 1. Packed
RGB, secondary UVs and descriptor prelighting remain unapplied.

`Chroma_MPLBumpAT.fx` requires kind-2 diffuse, normal, coverage and fallback
texture properties plus kind-0 `e_fCoverageScale0`. Its static cutout uses
single-sided MASK at 48/255 with unity tint, diffuse RGBA on UV0 and white
`COLOR_0` carrying normalized mesh alpha. This reduction requires version-3
mesh alpha of at least 96 on each referenced vertex, finite scaled UV0, and
alpha 255 throughout the coverage DDS. A coverage image must be an aligned,
single-level legacy BC3 DDS with exact payload length. Coverage RGB and the
normal and fallback textures remain preserved and unapplied. The cutoff
represents the primary bump pass's alpha equation in real arithmetic for the
accepted inputs. The original diffuse-only pass uses 96/255 with unity tint.

`Opaque_MaxCG1.fx` requires kind-2 `e_TextureDiffuse0` and `e_TextureGlow0`.
The glow image must have constant decoded RGB at its base level. The writer
binds the existing diffuse texture to both base color and emission on UV0. It
converts the constant glow RGB from sRGB to the linear `emissiveFactor` and
ignores the glow alpha. This keeps the diffuse tint while using shared PBR
lighting. The report retains the original glow resource and records the emitted
factor and texture index. This approximate mapping requires a consumer that
supports `pbr-emission-v1`. Nonuniform glow refuses the preview.

`AddAlpha_MaxC1.fx` requires exactly one kind-2 `e_TextureDiffuse0`. The bake
applies the source 16/255 alpha test per base-level texel and derives a separate
straight-alpha RGBA16 texture for unlit BLEND on UV0. For a passing texel with
linear RGB `c`, coverage is `max(c)` and straight RGB is `c / max(c)` when the
maximum is positive. Failing and black texels are transparent. This preserves
the additive contribution over black within quantization. Alpha-over attenuates
nonblack backgrounds, and filtering the derived texels differs from testing
alpha after sampling. The original image bytes are retained, and ordinary uses
of the same source use their own unmodified texture. The report gives the
derived texture index, digest and encoded size under `additive_preview`.

`Alpha_MaxCE1.fx` supports unskinned version 2 models. It requires kind-2
`e_TextureDiffuse0` and `e_TextureEnvironment`, and kind-0 `e_fGloss0`,
`e_fShininess0` and `e_fEnvMapStrength0`. Gloss must be in [0, 1].
Shininess and environment strength must be finite and nonnegative.

The bake keeps UV0 and diffuse RGBA and uses standard single-sided lit BLEND
with unity tint, metallic 0 and roughness equal to one minus gloss. The
diffuse alpha must be at least 16/255 in every decoded base-level texel so
the static tint's alpha test passes throughout the image. Inputs below that
range refuse the preview. The environment texture stays available in the
source report. Shared PBR lighting supplies the highlights, and the bake
omits the source environment sampling and runtime tint.

The two additional opaque spellings use the existing opaque scalar PBR defaults,
with source interpretation verified against the native RoF2 client. The CB1
spelling requires diffuse and normal texture properties; the CBGG1 spelling also
requires kind-0 bumpiness and shininess. Those scalar words stay raw and unapplied.

After validating a known used material's exact typed schema, the exact
case-sensitive string `None` on `e_TextureNormal0` means an absent optional normal
resource. Its raw source string/value remains unchanged, `resource_index` stays
null, and `normal_source_absence: "ExactNone"` plus a decision records why no image
is requested. Even a present archive member named `None` is ignored for that
normal property. Other strings (including `none`, `NONE`, and `NoneExtra.PNG`)
remain ordinary required image names. Diffuse, coverage, fallback, environment
and glow properties receive no absence exemption. Unknown unused materials remain
uninterpreted.

All required diffuse, normal, coverage, fallback, environment and glow resources resolve only
against the selected archive, using ASCII case folding with ambiguous member
names refused. Selected path-bearing names and missing resources refuse. Each
unique required 2D image passes the static RGBA decoder.

Legacy BC1/DXT1 DDS cubes with all six square faces are accepted for
environment-only uses, including their declared mip chains. One additional
legacy alpha RGB32 shape is accepted: six square tightly packed BGRA8 faces,
one effective mip (header count zero or one), flags `0x81007`, depth zero,
FourCC zero, pixel flags `0x41`, and RGBA masks
`00ff0000/0000ff00/000000ff/ff000000`. Its linear-size field must equal one
face's byte length; caps must be `0x1000`, caps2 `0xfe00`, and caps3/caps4 zero.
Pitched or padded rows, extra mips, incomplete payloads and trailing bytes are
not admitted by this RGB32 path.

Any cube or cube-face bit in the complete 128-byte DDS header prefix (including
the magic) selects strict cube validation. A marked DDS with incomplete faces
or any non-environment use is refused without a single-image
fallback. Each admitted face/mip passes the static CPU decoder. The report
records face extent, completed subresources, work, and a digest of framed
decoded RGBA8 rows in DDS face/mip order. RGB32 has a distinct versioned digest
domain; the public BC1-only validator and its digest remain unchanged. These
facts validate decoded samples, not native environment mapping or reflection.
The resolver retains the complete original image bytes in
`preserved_resources`; the report carries their hashes and source references.
Environment cubes remain preserved and unapplied, with no output texture or PNG.

Only normalized diffuse PNG enters the editable GLB. Source RGBA sample depth,
row orientation, and UV0 are preserved. The resolver retains packed vertex
RGB/alpha, secondary UVs, source parameters, raw auxiliary image bytes, and parsed
light and region records. The GLB uses shared runtime illumination. The Chroma
MPL cutout profiles and `Alpha_MPLBasicA.fx` apply packed mesh alpha through
`COLOR_0`.

For v2, `lighting` reports the retained inline records and `source_lighting` is
omitted. Terrain record zero and ordinary included placements require nonempty
inline word arrays matching their current vertex pools. Exclusion rows describe
their actual inline slices, including empty slices.

A larger placement array can also pass when a same-stem `.lod` member in the
selected archive identifies its complete ordered visual pool. The flat EQLOD
list must start at the selected base model and name distinct structurally valid
EQGM v3 models with no bones. Lookup uses case-folded exact member names and
validates the complete numeric fields. A named collision member is retained in
the metadata and excluded from the checked visual count. Each placement must
match the complete visual sum.

The optional `lod_lighting` table gives each verified chain's original member
identity, ordered visual member identities and vertex counts. Matched
placement rows reference a chain through `lod_chain_index` while retaining
their own lighting digest. The preview still uses base geometry and leaves
all inline lighting words unapplied. The strict public geometry builder and
the raw source diagnostic continue to compare counts to the current pool.

For v1, `lighting` is empty and `source_lighting` reports
`descriptor_version: 1` with handling `external-not-inspected-unapplied`. The
preview performs no external prelighting discovery or diagnostics. The status
leaves external prelighting presence, shape, and validity unknown. The selected
archive and descriptor remain intact as original rebake inputs. Retain those
originals to recover archive members. The returned parsed records and selected
raw images cover only their documented inputs. Loose lighting sidecars are
outside that retained data and outside preview identity.

Every `EqgPbrLimits` maximum can only be lowered. The loader rejects values
above the implementation maximum before opening the archive and names the limit
in the error. This includes `max_member_bytes` and `max_decoded_pixel_bytes`
for both 2D images and cubes. The standalone `CubeValidationLimits` maxima are
also reduce-only and produce field-specific errors when raised.

The `EqgPbrLimits.lighting` budgets govern v2 inline diagnostic work and
cumulative EQLOD dependency reads. The resolver charges dependency bytes,
records and names before extracting or parsing the relevant records. Preview
report, vertex and index limits also bound this verification. A v1
preview does no lighting diagnostic work and accepts zero values for those
budgets. The loader checks all lighting maxima before I/O for both versions, so
raised values still refuse. The v1 status consumes report budget under the
rules below.

Regular archive and descriptor bytes, directory metadata, member count/name
bytes, and every archive member's advertised uncompressed bytes are checked
before the existing source assembler. Unused archive members count too. Logical
source-record caps apply after assembly, which has already allocated its
vectors. Required raw image bytes are charged before retaining them. For 2D
images, decode work and normalized PNG bytes are charged after each decode and
auxiliary normalized images are discarded. For MPLBumpAT coverage, the eight
decode work units and one alpha scan unit per texel are charged before decode,
once per unique resource. Cube validation uses
`max_member_bytes` as its encoded byte limit and the remaining
`max_decoded_pixel_bytes` as its work limit. It checks the complete face-major
payload length and total work before decoding. Work counts eight bytes per
block-aligned physical pixel on each BC1 face/mip, or eight bytes per RGB32
pixel on each face. Validation uses one level at
a time and produces no cube PNG. These logical limits do not bound peak process
memory. In particular the pinned PFS dependency still inflates a block before
checking its final size, so this entry point requires trusted, stable local
files.

Before/after content digests cover original file handles and reopened paths, with
observed changes refused. Identity binds actual archive/descriptor/model/resource
bytes, selector kind, raw preserved data, exact material policy, resolver/shared
source fingerprints, dependency lock, and writer profile. Paths and timestamps
are excluded. This is content identity, not filesystem authentication or hostile
concurrent mutate-and-restore detection. Conversion and final GLB revisions are
separate. The CLI owns its load-to-write scope; editing the returned public scene
or a GLB requires a future identity normalization/reimport contract.

Report record and string counters are conservative projection work units, including
generated decisions (including optional-normal absence), lighting/geometry
rows, and duplicated resource-use projections. The preview reserves generated
material decision space only for materials referenced by included geometry. All
material and property rows, including unused rows, still count toward the raw
source and report budgets. V1's mandatory `source_lighting` object adds one
`max_report_records` unit and 32 `max_total_name_bytes` bytes for its handling
string. Both charges occur once, after the ordinary source/report projection
preflight. The separate `max_report_json_bytes` cap still bounds the
complete formatted report, including the metadata object's JSON syntax and keys.
The JSON report owns bounded raw-word projections, resource hashes/uses,
v2 inline lighting record hashes/counts or the fixed v1 lighting status,
geometry accounting, actual scalar choices, and omissions.
Raw nonfinite scalar bits serialize as integers. The CLI stages the real common
writer output through an outer closed temporary pathname, checks encoded GLB and
complete report sizes, reopens and syncs the resulting file, and only then
persists it to the destination. Every precommit refusal preserves an existing
output. An stdout failure after persistence cannot roll back that artifact.

## Read-only material inventory

The separate `eqg_pbr_inventory` example accepts explicit binary descriptors v1
and v2 and emits only JSON on stdout:

```sh
cargo run --locked --offline --example eqg_pbr_inventory -- \
  --descriptor-member zone.zon zone.eqg
cargo run --locked --offline --example eqg_pbr_inventory -- \
  --descriptor-file zone.zon zone.eqg
```

Exactly one descriptor selector and one archive positional are required. Unknown,
duplicate, conflicting, missing-value, and extra arguments refuse. There is no
output pathname or artifact writer. Use `--` before positional filenames starting
with a dash, or `--descriptor-file=--zone.zon` for a dash-prefixed selector value.

`eqg::pbr_visual::inspect_eqg_pbr_materials` returns an
`EqgPbrMaterialInventory`. It retains every material keyed by mesh and table
ordinal, including duplicate declared IDs, raw offsets, shader names or nulls,
and ordered properties with exact kind/value words and kind-2 strings. Repeated
model slots refer to one mesh. Required materials are referenced by surviving
material triangles in the terrain and selected placed objects. Both exact
zero-area exclusions apply when finding these references. Descriptor v1 includes
placement zero; v2 excludes its terrain-lighting metadata record.

Every required material is checked against the same exact typed schema policy
as the preview. All incompatible rows are reported together, including unknown
and null required shaders. Unused materials remain uninterpreted. Required
kind-2 strings receive safe-name and ASCII-case-folded archive lookup facts,
including missing and unsafe names, even if their shader schema is unsupported.
These facts assign no texture role or meaning to unknown shaders. Ambiguous
archive member names, parse/assembly errors, and invalid required material
references remain hard failures. Invalid shader, property-name, and kind-2 string
offsets are structural parse failures even in unused or unknown-shader rows;
uninterpreted means structurally valid records without assigned semantics.
Exactly one distinct terrain mesh is required; repeated model slots referencing
the same terrain remain valid. Unselected
triangle material references and geometry completeness are not checked.

**Readiness is always not evaluated.** Schema compatibility and advertised member
presence do not validate texture decoding, geometry, lighting, conversion, or
native appearance. No texture bytes are decoded, no geometry is bridged, and no
lighting is evaluated. Preview admission is determined separately for each
selected source by the conversion path.

The inventory uses the preview's archive/snapshot guards and reduced-only
`EqgPbrLimits`. Every advertised archive member counts before assembly, including
unused members. Source-record limits apply after assembler allocations; report
projection rows/strings and final formatted JSON are bounded. Before projecting
material rows, the shared source budget charges every material and property
record, material name, shader, property name, and kind-2 string. Inventory
retains the shared projection allowances for meshes, placements, and the
report. The preview's per-material allowance for generated decisions applies
only to previews. Inventory charges its own lookup rows, copied archive names,
and schema diagnostic strings as it builds them. `max_total_name_bytes`
independently bounds archive directory names and source/report strings.
Repeated output strings incur repeated charges. Texture decoding, retained
image, geometry bridge, and GLB budgets perform no work in this API.
These logical bounds do not establish peak RAM limits or remove the existing PFS
inflation ceiling; trusted stable regular files are required. Inventory assembles
from the already-selected descriptor bytes and retained bounded archive reader,
using the generic loader's shared assembly logic. Each distinct exact model is
read once; its identity hashes the same bytes passed to the mesh parser. Streaming
model identity rows and their name/hash strings are charged before allocation;
the shared source budget still reserves the complete projection after assembly.
Final original-handle and reopened-path content checks still refuse observed
source changes; hostile concurrent mutate-and-restore detection is not guaranteed.

Archive, explicit descriptor, model content, implementation sources (including
module wiring), and dependency lock contribute to inventory identity. Paths and
timestamps do not. The implementation revision is a conservative source
fingerprint, not executable attestation: formatting production source may change
it. Selected source files are hashed verbatim, including comments and inline
`cfg(test)` code. The CLI example and separate `pbr_visual/tests.rs` source do not
contribute to the library report fingerprint. The standard Cargo package includes the lockfile and CLI
example; manually pruned source distributions are not a supported packaging path.
The static preview for both descriptor versions requires exactly one distinct
terrain mesh and supported geometry and resources. A converted source establishes
only the offline static preview scope. Whole-zone compatibility, gameplay,
dynamic actors, and native appearance parity require separate validation.

The exact `Opaque_MaxCBSE1.fx` name also uses the existing opaque source profile,
with the same five typed properties as `Opaque_MaxCBSGE1.fx`. Verified against
the native RoF2 client, its source interpretation supports ordinary opaque
coverage; this does not establish identical native shader appearance. Diffuse
RGBA is emitted with white factors, metallic 0, roughness 1, and single sided
rendering. Referenced normal and environment images must still validate and
remain preserved with source property order and scalar words; their sampling
and source arithmetic remain unapplied and are reported as omissions. Schema
compatibility in inventory does not establish image, conversion, or rendering
readiness.
