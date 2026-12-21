# Preserve local triangles in shared collision GLBs

[PR #235](https://github.com/djhenry/eqoxide_asset_server/pull/235) added direct
rigid EQG collision candidates to the offline inspector. It preserved model
vertices and instance transforms, but the [current collision contract](static-collision-contract.md)
also requires every triangle to survive the rounding of three translated world
vertices to binary32. A small face far from the origin can fail that check even
though its local vertices and the GLB instance matrix describe a valid triangle.

## Evidence

A read-only replay used the current prepared placement matrices and source mesh
candidates, including the flag and exact local zero-area rules. It checked
binary32 projections in both server and glTF axes, counting each affected
instanced triangle once. The first failures in Blacksail and Buried Sea also
matched the writer's owner and triangle diagnostics.

| q16 project | Direct candidate triangles | Collapsed in either frame | Affected placements | Collapsed faces below the simple model's local normal cutoff |
|---|---:|---:|---:|---:|
| Blacksail | 68,645 | 20 | 10 | 10 |
| Buried Sea | 671,872 | 142 | 26 | 42 |
| Feerrott2 | 639,646 | 0 | 0 | 0 |
| Atiiki | 280,354 | 0 | 0 | 0 |

In the two refusing projects, the corresponding binary64 replay retained all
162 faces in both axes. Some cases failed only in the glTF frame because
rounding changed with evaluation order. This replay uses binary64 for diagnosis.
It does not establish that world-space projection in binary64 preserves all
finite binary32 input triangles.

An audited native simple actor segment path inverse-transforms both endpoints
into model space, then tests them against model-local triangles. Its normal
preparation also takes place before placement scaling and translation. The
survey compares the local geometric cross length to the observed cutoff
of `2^-23` after storing the normal components at source precision. The count
is a diagnostic for that path. It does not establish every DAT actor's
registration, query mode, contact result or matching arithmetic in a native
run. Of the 162 affected faces, 110 are at or above that model-local cutoff.
Omitting all projection failures would therefore remove faces that cannot be
classified as invalid by the observed small-face rule.

## Proposed geometry profile

Keep binary32 glTF POSITION attributes, indices, node matrices and the current
owner records. Keep source query-unit declarations independent. Add one
required reader capability, provisionally `static-collision-local-triangles-v1`,
to select this validation profile. Bake identity includes the selected profile.
The capability carries no game or source-family discriminator, and WLD,
EQG and authored assets can all use the same reader.

For an opted-in artifact:

- Validate every declared local mesh and referenced triangle, including meshes
  without instances. Require finite binary32 positions and nonzero geometric
  area in represented local coordinates. Use an exact zero predicate for
  binary32 coordinates or a certified fast path with an exact fallback.
- Require the existing finite affine, positive uniform-scale and proper
  rotation checks in both bases. Check that the represented linear map has
  positive determinant. Under an invertible affine map a nonzero local triangle
  remains nonzero. Translation cannot alter its area.
- Certify a conservative finite world bound in both bases for the indexed
  vertices only. The binary64 product of two finite binary32 numbers is exact.
  For each transformed coordinate, enclose the sum of three products and the
  translation with directed rounding or an exact sum. Narrow minima toward
  negative infinity and maxima toward positive infinity. Refuse geometry if
  its bounds cannot be certified and represented in the existing finite
  binary32 bounds API. Ordinary nearest rounding can narrow a bound and
  introduce a false miss. A nearest binary64 transform can itself erase a
  local edge at sufficiently large translation.
- Keep indexed work and resource limits. The validation path computes a bound
  and retains local pools and matrices. It does not store an expanded world
  triangle buffer. Unused vertices require finite local values and do not
  participate in indexed world bounds.

The legacy entry points still select existing binary32 world-face validation.
The new profile requires a compatible producer and client decoder. Earlier
decoders refuse the required capability. Blender and ordinary glTF tools can
continue to read the same geometry and transforms. Their rendering precision
and any baking of object transforms are independent of the collision decoder.

## Implementation and acceptance

Use a witness with local vertices `(0,0,0)`, `(2^-20,0,0)` and
`(0,1,0)` and a translation of `(4096,0,0)`. The two points of the
short edge collapse in binary32 world coordinates. Its exact indexed X
range is `[4096, 4096 + 2^-20]`, and the tight outward binary32 range
is `[4096, 4096 + 2^-11]`. The same vertices translated by `2^100`
also collapse in binary64 world coordinates. They still fit within an
outward binary32 range of `[2^100, 2^100 + 2^77]`.

1. Implement the geometry profile in the common client decoder and producer
   writer. Use an authored conformance fixture where different local vertices
   round to the same world point. Assert the legacy writer and reader refuse
   it, and both new paths accept it and retain identical local positions,
   indices and matrix. Exercise both source-axis and GLB-axis signs.
2. Check producer and decoder decisions against an independent exact dyadic
   bound oracle. Cover positive and negative half-ULP boundaries, cancellation,
   maximum finite extents, tiny positive scales, true local degeneracy,
   overflow and invalid transforms. Verify unused vertices and resource
   budgets. A conservative result must enclose every indexed transformed
   point. A failed bake must preserve the previous artifact.
3. Add explicit selection to the q16 collision example after the new reader
   exists. Verify Blacksail and Buried Sea emit all of the retained direct
   triangles and decode with the new profile. Use Feerrott2 and Atiiki to
   verify admission of existing instances. Compare terrain-only output and
   unmodified profile fixtures byte-for-byte.
4. Validate queries separately. Candidate queries should intersect the retained
   mesh in its local frame or use equivalent arithmetic that subtracts the
   instance origin before evaluation. World bounds remain a coarse filter.
   Verify hit classification and reported values against both geometric
   fixtures and native captures before making gameplay claims. This geometry
   capability carries no query operation or online activation.

The native small-face test may later provide a source-specific bake filter
after its applicable model paths, arithmetic and acceptance corpus are
verified. That work is independent of the choice to preserve a valid local
triangle through a GLB instance.
