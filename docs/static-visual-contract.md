# Static visual inspection contract

The normalized static writer accepts resolved scene data through `static_scene::StaticScene` and `write_static_visual`. It is intended for source adapters and authored enhancements alike. It has no source-family discriminator and does not interpret native shader names or collision flags.

Positions, normals and instance matrices enter in server geometry axes. Triangle indices use counterclockwise winding in those axes. The writer applies `(sx, sy, sz) -> (sx, sz, -sy)` to geometry and conjugates instance matrices by the same transform. The mapping has positive determinant, so winding is preserved. Unit scale is one game unit per numeric glTF meter as an authoring convention; it is not a measurement of physical scale. Static geometry receives no actor-origin height correction.

The first profile accepts translation, proper rotation and positive uniform scale. Unsupported reflections, shear, nonuniform scale and projective transforms fail. Importers must resolve or bake unsupported transforms before calling the writer. Mesh references remain shared across instances.

Materials carry resolved standard glTF base-color RGBA factors, optional base-color textures, opaque/mask/blend modes, a normalized MASK cutoff, and an explicit double-sided choice. Texture and factor colors multiply according to glTF semantics. Full optional per-primitive RGBA vertex colors are emitted as `COLOR_0`; an uncolored primitive sharing the same vertex pool stays uncolored. Normals, UVs, references, finite world coordinates, normalized color/material values and PNG input are validated before output replacement. PNG streams must have valid complete chunk boundaries/CRCs and a terminal IEND with no trailing data; APNG requires a separate animation capability and is rejected. PNG chunk count is limited to 100,000. Each encoded PNG is limited to 64 MiB; decoded dimensions are limited to 8192 pixels per axis and decoder allocation to 64 MiB. Excessive input fails explicitly.

Source adapters can prepare materials through `source_material::normalize_material` and textures through `decode_static_texture`. `SourceMaterial` describes supplied RGBA, a texture reference, opacity/cutout mode, sidedness and any texture sequence. Normalization preserves RGB and multiplies supplied factor alpha by blend opacity once. Opaque and mask modes preserve the supplied factor; explicit byte cutoffs become normalized MASK thresholds. Additive surfaces and any texture sequence are refused by this static baseline.

`TextureDecodePolicy::PreserveRgba` retains decoded texture color/alpha; `PaletteIndexZero` additionally recovers palette-index-zero transparency for supported paletted BMPs. Common textures keep their own sample alpha, including 16-bit PNG precision, and do not contain material opacity. Importers must associate texture reuse with its decode policy: keyed and ordinary views of one palette image are distinct, while blend opacity belongs to materials. The existing legacy texture wrapper retains its previous RGBA8 opacity baking; its already-scaled output is not input to this common path.

Common decoding checks encoded size, dimensions and decoded payload before excessive allocations, and rejects animated or incomplete PNG containers. DDS cube, volume and array resources require a different representation and are refused rather than flattened to one face or slice. DX10 DDS input currently accepts unknown/conventional-straight or explicit straight alpha metadata; other declarations, including premultiplied, opaque and custom alpha, fail until they have an explicit normalization policy. The [DDS header specification](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header-dxt10) distinguishes these declarations from material blend modes. These limits do not bound total process memory.

Static source decoding additionally supports exactly the legacy 2D A4R4G4B4 DDS form: pixel flags `0x41`, FourCC zero, 16 bits and R/G/B/A masks `0x0f00/0x00f0/0x000f/0xf000`. Little-endian words expand each channel by `nibble * 17` into RGBA8 PNG, preserving alpha and source row order without color or normal transforms. The complete declared mip payload must match exactly before pixel allocation; zero mip count means one level, and a positive count cannot exceed the geometric chain. Both `DDSD_WIDTH` and `DDSD_HEIGHT` header flags are required for this packed format. The advisory caps, pixel-format and mip-count header flags may be absent when reading; they do not suppress the declared mip count. One-level DDS honors an explicit row pitch; multiple levels require tight rows at every level, and padded mip chains, truncated levels and trailing bytes fail. Only the base level becomes PNG; callers retain original source bytes. Cube/volume resources and depth declarations remain unsupported. Other 16-bit layouts and the legacy texture wrapper gain no support. See Microsoft's [DDS header](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header), [pixel format](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-pixelformat) and [D3DFORMAT ordering](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dformat) specifications. These mip checks apply specifically to this packed format.

Static source decoding also accepts the tightly packed, single-level RGB24 DDS
form with BGR byte order and no alpha mask. It requires texture-only caps, zero
depth and mip count, and a `LINEARSIZE` field that exactly matches the complete
pixel payload. The RGBA8 PNG preserves source row order and uses alpha 255.
The existing static byte and dimension limits apply.

This preparation seam does not interpret source shader names, build zone geometry or placements, or enable package publication. Source adapters still need to resolve those facts and unsupported features explicitly.

The [EQG geometry bridge](eqg-static-geometry.md) consumes raw assembled geometry with explicit caller-resolved material, color and UV-use bindings. It produces this same `StaticScene` interface and reports omitted source roles. Shader interpretation, component conversion and package activation remain separate gates.

The writer validates input before staging output in the destination directory and atomically replaces the destination only after complete serialization and file synchronization. On Unix, successful fresh and replacement artifacts have mode `0644`, independent of the temporary file's initial mode or the replaced artifact's permissions. A validation or publication failure preserves the existing destination. The containing directory is not synchronized, so this is atomic replacement during normal operation, not a guarantee of rename durability after power loss.

The document's `extras.eqoxideAsset` header contains `schemaVersion: 1`, `role: "visual"`, `coordinateProfile: "eqoxide-static-y-up-v1"`, `unitScale: 1` (the writer emits the numerically equivalent JSON value `1.0`), `bakeRevision`, and `requirements` (the existing reader-requirements structure). The bake revision identifies input and conversion policy; it is not a hash of the GLB itself or the manifest revision. A publishing adapter must derive it from its source, enhancement and policy inputs. Reader 2 with `static-visual-v1` identifies this baseline. Artifacts with vertex colors additionally require `vertex-rgba-v1`.

These requirements are reserved producer declarations. Current clients advertise reader 1 only. This preparation path does not enable package publication or change current legacy/staging output. Isolated client CPU/GPU inspection tools are separate from production package loading and renderer activation. The future package publisher must bind the artifact and its requirements through the existing manifest; merely placing a new GLB in an old asset path is insufficient.

The profile covers static visual inspection. Additive blending, texture sequences, secondary UVs, skins, animation, collision, regions and dynamic actors need additional explicit contracts and implementations. No movement, navigation, server landmark alignment, or gameplay readiness is implied by a successful GLB decode.

For an artifact without native input, run:

```sh
cargo run --example static_visual_fixture -- output.glb
```

The example exercises asymmetric geometry, two instances of one mesh, a tinted textured MASK material with nondefault alpha/cutoff, and full vertex color. It reopens the written artifact and reports its header, requirements, instance count and world bounds. This validates the writer boundary; source-adapter equivalence and runtime landmark acceptance are separate follow-on gates.

To exercise source preparation without native input:

```sh
cargo run --example source_material_fixture -- source-materials.glb
```

This example decodes a partially transparent 16-bit PNG and normalizes three tinted blend materials at 25/50/75-percent opacity, sharing one texture. It reopens the GLB, verifies original RGBA16 samples and reports the written factors. Inspect the result using the client's common GLB tools. It does not exercise native zone extraction, coordinates or server landmark alignment.

Producer/consumer conformance is checked in CI from both repositories against explicitly pinned counterpart commits. The client script `scripts/check-static-visual-fixture.sh CLIENT_CHECKOUT PRODUCER_CHECKOUT` regenerates the synthetic artifact, compares it with the client fixture and runs the CPU decoder probe, using locked dependencies. Intentional contract or fixture changes require reviewing the counterpart pin and both fixture expectations together.

The additive [scalar PBR material profile](static-pbr-materials.md) uses an opt-in
material-policy writer and a distinct required capability. It preserves this
compatibility writer and its existing fixture.
