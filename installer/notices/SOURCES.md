# Pinned notices for registry crates that omit the legal text

These fallback notices are used only for the exact versions listed when the
published registry crate archive omits its own LICENSE file. All source crates
remain unmodified, and their Cargo.lock checksums identify the corresponding
registry source downloads.

- FlatBuffers 25.12.19, Apache-2.0. Copyright 2018 Google Inc. (source headers).
  Original crate: https://crates.io/api/v1/crates/flatbuffers/25.12.19/download
  Upstream crate commit: 7e163021e59cca4f8e1e35a7c828b5c6b7915953.
  Verbatim root license: https://raw.githubusercontent.com/google/flatbuffers/7e163021e59cca4f8e1e35a7c828b5c6b7915953/LICENSE
  No root NOTICE file at that commit.
- SeaHash 4.1.0, MIT. Upstream package authors: ticki and Tom Almeida.
  Original crate: https://crates.io/api/v1/crates/seahash/4.1.0/download
  Package repository: https://gitlab.redox-os.org/redox-os/seahash
  Crate commit: 94b632aeac099031c373599313d5b5f0acbbaec0.
  The old repository/commit LICENSE endpoint is unavailable. The separately
  retained MIT license text (no copyright heading in the original notice)
  comes from the project mirror at
  https://raw.githubusercontent.com/redox-unofficial-mirrors/seahash/74c02182146d1edd7c91a9e6eddefc7390682a70/LICENSE .
  This matches the MIT declaration and authors in the 4.1.0 crate metadata;
  we do not claim that the mirror commit is the crate source revision.
- Selectors 0.32.0, MPL-2.0. The Servo Project Developers (crate metadata).
  Original covered source: https://crates.io/api/v1/crates/selectors/0.32.0/download
  Source repository: https://github.com/servo/stylo (crate commit
  4ba7bdb4040a909bf3d6e326b229602c93014618, selectors directory).
  The crate source headers identify MPL-2.0, https://www.mozilla.org/MPL/2.0/.
  The standard MPL-2.0 legal text is also included in adblock 0.14.0's crate
  LICENSE; a byte-identical copy is supplied with the missing selectors notice.

The source package license declarations and original source headers remain
authoritative. The separate EasyList/EasyPrivacy resource notices are delivered
under resources/adblock and duplicated in the distribution's licenses folder.
