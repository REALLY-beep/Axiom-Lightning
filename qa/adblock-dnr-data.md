# Beta.5 DNR data: offline compiler, licensing and acceptance

The optional DNR experiment uses only a static local declarativeNetRequest extension. Its root is resources/adblock-dnr/extension and its immutable files are manifest.json, control.html (inert options page, no script), rules/allow.json and rules/blocks.json. Parent folder metadata.json records source revisions, input and output SHA-256, counts, compiler digest, quota policy and license/notice hashes; NOTICE.md and CC-BY-SA-3.0.html are separate data license resources. The DNR derivative lists remain CC BY-SA 3.0, with attribution to The EasyList authors. Application/compiler code remains MIT.

## Reproduction

From the repo root (Node, local pinned inputs; no network):

    node qa/compile-adblock-dnr.cjs resources/adblock target/dnr-repro-new

Re-run to a different fresh ignored directory and verify all seven SHA-256 values against resources/adblock-dnr. The compiler checks the pinned Beta.4 vetted inputs and their source manifest/legal code before creating any output. The fixture self-tests cover literal domain boundary, grouped hosts, source and negative source domains, third-party, resource type, request method, allow priority, match-case, badfilter, unknown exception overlap fail-open and whole-top-host document exception guard. Only the source's supported data subset is converted; no executable code from filters is interpreted.

## Scope and activation

The generated lists contain 6,130 block DNR entries representing 62,647 supported upstream-derived blocking atoms, 1,305 ordinary allow exceptions and 30 additional allow-only safety guards (two static sets, both mandatory enabled: allow=1,335 and blocks=6,130). Exact host-only patterns with identical conditions are grouped using requestDomains (at most 128 per rule). All 7,465 static DNR entries fit the guaranteed 30,000 rule quota. The compiler refuses to emit a partial pair if future inputs exceed it. The host must verify the actual runtime quota, both enabled sets and applicable site allowlist before activating; allow must never be disabled while blocks remain active. Failure falls back to the native engine.

Blocks are limited to ordinary script/stylesheet/image/font/XMLHttpRequest/ping resource kinds and HTTP GET/HEAD. Mixed subdocument resource scopes are narrowed, purely frame/media/document/object/etc. blocks are omitted. Four upstream document exceptions are conservatively translated to an ordinary-resource allow for the entire affected top hosts (Chromium 145+ topDomains required). This avoids accidentally blocking resources on a protected page. No player API manipulation, anti-AdBlock/verification bypass, media stream rewriting, network redirects, request/response header modification, CSP modification, remote code, content scripts, background workers or extension incognito access. Native CSS and native legacy network fallback are separate; this DNR compilation deliberately does not transform native legacy network rules. It does not claim complete parity or all video ad removal.

Official API documentation: https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

## Independent native proof

The byte-identical generated extension was loaded in a fresh disposable WebView2 Runtime 159.0.4402.78 profile on a non-input Windows desktop; both static sets were reported enabled with 322,535 static rules remaining on that runtime (330,000 minus 7,465). No dynamic/session filters initially. Separate capability tests verified topDomains/excludedTopDomains, nested iframe distinction, dynamic/session/static lifecycle and restart persistence. Native local fixture requests used process-local hostname-to-loopback mapping and never contacted real advertising services: ordinary third-party mock script/image blocking, ordinary first-party and normal content, allowed scoped exception, auth allow-only guard, document top-host guard, POST/media/document protection, full disabling and extension removal were tested. See the project QA report for the actual native and packaging acceptance outcomes.

This local proof confirms ordinary DNR filtering, not live coverage of every ad service or YouTube pre-roll. Do not infer foreground performance or video-ad blocking from these controlled checks.
