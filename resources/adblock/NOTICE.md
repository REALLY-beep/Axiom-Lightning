# EasyList / EasyPrivacy data notices

The EasyList authors (https://easylist.to/) created the original EasyList and EasyPrivacy filtering data. Their published repository contents are available under GPL-3.0-or-later OR CC BY-SA 3.0 Unported or later, unless noted otherwise. Lightning chooses CC BY-SA 3.0 Unported for the two adapted data files in this directory.

License: https://creativecommons.org/licenses/by-sa/3.0/ ; the official English legal code is included as CC-BY-SA-3.0.html. Upstream license: https://easylist.to/pages/licence.html . The separate adapted list data retains this license; it is not re-licensed under the browser code MIT license. EasyList authors do not endorse Lightning.

Lightning changed the selection and normalized network resource restrictions: unsupported directives, positive site access/security and media-related rules, unanchored blocking patterns and complex cosmetics are omitted; safe allow-only exceptions for security and playback are retained; positive rules are limited to ordinary resource kinds and third-party requests, apart from a single reviewed ordinary page-ad route scoped to its own site. Selected ordinary outside-player ad-slot selectors and upstream exceptions are retained. Some normal ads and trackers can remain. Matching never guarantees filtering in-stream video advertisements. See sources.json for the pinned versions, commits, source SHA-256, derivative hashes and rule counts. Original source snapshots can be retrieved from the upstream distribution/repository and verified against their hashes.

- EasyList: https://easylist.to/easylist/easylist.txt (revision cb690a89ed8a411c7363c724649f755f5866fc15, version 202612312036).
  Adapted as easylist-lightning.txt.
- EasyPrivacy: https://easylist.to/easylist/easyprivacy.txt (revision a6dfcd65c24456bed56c500ddb8d30512f877b48, version 202612312049).
  Adapted as easyprivacy-lightning.txt.
