# AdBlock data: provenance, review, reproducibility (Beta 4)

The five independent data resources in resources/adblock are a reviewed derivative of the official EasyList and EasyPrivacy lists, separately licensed CC BY-SA 3.0 Unported. Application code remains MIT. Keep the attribution, source version/commit and SHA-256, adaptation notice, legal code and derivative hashes together; do not relabel the adapted lists MIT. See resources/adblock/NOTICE.md and sources.json.

This is a data-only subset for ordinary advertising and tracker filtering. The offline compiler deliberately restricts blocking to ordinary resource kinds and reviewed source sections, with conservative special-case handling of some tracker XHR and one ordinary site-specific page-ad route. It rejects protection/verification/access-related and shared media blocking rules, ordinary exceptions are retained, scriptlets/actions/redirects/CSP/removeparam and unsupported extended cosmetic rules are not executed. This cannot guarantee removal of every ad or video pre-roll. Unknown origin/context, media and unsupported combinations must fail open in the browser adapter. Never treat a no-ad sample alone as evidence of blocking.

## Pinned upstream input files

Place these exact byte-for-byte snapshots in a separate fixture directory. Do not replace them with newer versions without review and new pinned hashes in the compiler/source metadata.

- easylist.upstream.txt: https://easylist.to/easylist/easylist.txt, version 202612312036, commit cb690a89ed8a411c7363c724649f755f5866fc15; upstream repository: https://github.com/easylist/easylist/tree/cb690a89ed8a411c7363c724649f755f5866fc15 .
- easyprivacy.upstream.txt: https://easylist.to/easylist/easyprivacy.txt, version 202612312049, commit a6dfcd65c24456bed56c500ddb8d30512f877b48; upstream repository: https://github.com/easylist/easylist/tree/a6dfcd65c24456bed56c500ddb8d30512f877b48 .
- upstream-licence.html: https://easylist.to/pages/licence.html (original upstream license page).
- CC-BY-SA-3.0.html: https://creativecommons.org/licenses/by-sa/3.0/legalcode.en (official English legal code).

The live subscription URLs change over time. The matching exact-byte snapshots were retained in the original ignored QA fixture; the pinned upstream commits identify their source revisions, and the SHA-256 values in resources/adblock/sources.json identify the downloaded bytes. If obtaining a historical input later, verify against those hashes; do not quietly treat a newer live list as the pinned snapshot. Raw original input snapshots are not part of the public application's runtime payload.

## Offline reproduction and fixture tests

From the repository root, with Node installed:

    node qa/build-safe-adblock-lists.cjs <snapshot-dir> <fresh-ignored-output-dir>

The generator requires the pinned source and license SHA-256, verifies source headers, and exercises synthetic checks covering dedicated-domain ordinary advertising and tracker blocking syntax, rejection of executable/redirect/CSP/removeparam/verification/shared-media filters, signed-out-neutral page-ad and outside-player cosmetic rule restrictions, preserved @@ and #@# corrections, domain-scoped generichide, and badfilter cancellation. This invocation reads only local files and produces exactly five artifacts. It makes no network requests and it never launches a browser.

Run twice with different output directories, then compare all five SHA-256 values with resources/adblock and the derivative hashes in sources.json. Run native matcher and isolated WebView2 fixtures separately for behavioral verification; a successful text compiler test is not evidence that every imported rule is supported or that any live website ad was blocked.

To refresh lists, review official input revision changes and license, modify the pinned compiler values, test network/cosmetic rules and allow exceptions, regenerate in a temporary directory, and verify/package/sign the complete browser data update. Never auto-execute untrusted filter list directives or update these rules by downloading code at runtime.
