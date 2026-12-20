# SubCraft SPP reader

Astrae vendors the reader from `vendor/subcraft-spp` in Bevy Editor at revision `d534202143c5e8a71600ccebc415921690baf254`. The editor is its only consumer in this workspace. Local changes apply Rust formatting, iterate the three JP2 colour planes together and test rejection of truncated cache images. See [LICENSE-MIT](LICENSE-MIT) for the upstream notice.

The reader modules are from [SubCraft](https://github.com/Aalzard/subcraft/tree/5adf219b18b5b33bc26ca82bd972af601ab0ed21/crates/mesh/src/spp) at revision `5adf219b18b5b33bc26ca82bd972af601ab0ed21`, with the upstream MIT notice. Bevy Editor supplies its own entry point for mesh geometry, project metadata, texture caches, and bitmap resources.

Bevy Editor's version 0 reader uses the wire format documented in Material Painter's `src/spp/document.rs` at revision `1456397558798e5ef51588270db85bf3c310332f`. Both versions share the SubCraft value model and project extraction.
