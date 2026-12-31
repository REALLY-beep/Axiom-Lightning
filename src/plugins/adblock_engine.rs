//! Optional ABP-compatible matcher. Only publisher-pinned, reviewed data is
//! loaded. No executable resources, scriptlets, redirects or header changes.
use adblock::{
    Engine,
    lists::{FilterSet, ParseOptions},
    request::Request,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};
use url::Url;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

const SOURCES: &str = "resources/adblock/sources.json";
const EASYLIST: &str = "resources/adblock/easylist-lightning.txt";
const EASYPRIVACY: &str = "resources/adblock/easyprivacy-lightning.txt";
const MAX_LIST: usize = 8 * 1024 * 1024;
const MAX_CSS: usize = 256 * 1024;
const MAX_SELECTOR: usize = 2048;
const LIST_REASON: &str = "EasyList / EasyPrivacy";

#[derive(Deserialize)]
struct Sources {
    schema: u32,
    sources: Vec<ListInfo>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct ListInfo {
    title: String,
    upstream_version: String,
    file: String,
    sha256: String,
    bytes: usize,
    retained: usize,
}

pub(super) struct ListEngine {
    engine: Engine,
    pub(super) versions: Vec<ListInfo>,
}

fn verified(root: &Path, path: &str, max: usize, expected: &str) -> Result<Vec<u8>> {
    let bytes = crate::updates::install::read_managed(root, path, max)
        .with_context(|| format!("Нет проверенного файла {path}"))?;
    ensure!(
        !bytes.is_empty() && format!("{:x}", Sha256::digest(&bytes)) == expected,
        "Файл {path} не соответствует этой сборке"
    );
    Ok(bytes)
}

impl ListEngine {
    pub(super) fn read() -> Result<Self> {
        let exe = std::env::current_exe()?;
        Self::read_at(exe.parent().context("Нет каталога приложения")?)
    }
    fn read_at(root: &Path) -> Result<Self> {
        let bytes = verified(
            root,
            SOURCES,
            65536,
            env!("LIGHTNING_ADBLOCK_SOURCES_SHA256"),
        )?;
        let sources: Sources = serde_json::from_slice(&bytes)?;
        ensure!(
            sources.schema == 1 && sources.sources.len() == 2,
            "Неизвестный формат списка AdBlock"
        );
        let mut filters = FilterSet::new(false);
        for (title, file, path, expected) in [
            (
                "EasyList",
                "easylist-lightning.txt",
                EASYLIST,
                env!("LIGHTNING_ADBLOCK_EASYLIST_SHA256"),
            ),
            (
                "EasyPrivacy",
                "easyprivacy-lightning.txt",
                EASYPRIVACY,
                env!("LIGHTNING_ADBLOCK_EASYPRIVACY_SHA256"),
            ),
        ] {
            let info = sources
                .sources
                .iter()
                .find(|info| info.title == title && info.file == file && info.sha256 == expected)
                .context("Некорректная запись о списке AdBlock")?;
            ensure!(
                info.bytes > 0
                    && info.bytes <= MAX_LIST
                    && info.retained > 0
                    && !info.upstream_version.is_empty(),
                "Некорректный размер списка AdBlock"
            );
            let data = verified(root, path, MAX_LIST, expected)?;
            ensure!(
                data.len() == info.bytes,
                "Размер списка не соответствует поставке"
            );
            filters.add_filter_list(String::from_utf8(data)?, ParseOptions::default());
        }
        Ok(Self {
            engine: Engine::new_with_filter_set(filters),
            versions: sources.sources,
        })
    }

    pub(super) fn reason<'a>(
        &self,
        url: &Url,
        page: &Url,
        kind: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
        method: &str,
        legacy: Option<&'a str>,
    ) -> Option<&'a str> {
        let ty = request_type(kind)?;
        // No document, media, text-track, WebSocket, unknown or worker-initiated
        // matching. The existing adapter handles dedicated media ad hosts only.
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(page.scheme(), "http" | "https")
            || !["GET", "HEAD", "POST"]
                .iter()
                .any(|m| method.eq_ignore_ascii_case(m))
        {
            return None;
        }
        let request = Request::new(url.as_str(), page.as_str(), ty, method).ok()?;
        let result = if legacy.is_some() {
            // A list exception must also override the historical local rule.
            self.engine
                .check_network_request_subset(&request, true, true)
        } else {
            self.engine.check_network_request(&request)
        };
        result
            .should_block()
            .then_some(legacy.unwrap_or(LIST_REASON))
    }

    pub(super) fn cosmetics(&self, page: &Url) -> CosmeticPlan {
        let resources = self.engine.url_cosmetic_resources(page.as_str());
        // Do not consume injected_script, procedural_actions, redirects or CSP.
        CosmeticPlan {
            css: safe_css(resources.hide_selectors, page),
            generichide: resources.generichide,
            exceptions: resources.exceptions,
        }
    }
    pub(super) fn generic_css(
        &self,
        page: &Url,
        classes: &[String],
        ids: &[String],
        exceptions: &HashSet<String>,
    ) -> String {
        // The same immutable URL policy already selected by State::style.
        // Generichide pages never request a generic scan.
        safe_css(
            self.engine
                .hidden_class_id_selectors(classes, ids, exceptions),
            page,
        )
    }
}

pub(super) struct CosmeticPlan {
    pub(super) css: String,
    pub(super) generichide: bool,
    pub(super) exceptions: HashSet<String>,
}

pub(super) const CONTEXTS: &[COREWEBVIEW2_WEB_RESOURCE_CONTEXT] = &[
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
];

pub(super) fn request_type(kind: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> Option<&'static str> {
    match kind {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => Some("script"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => Some("stylesheet"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Some("image"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => Some("font"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => Some("xmlhttprequest"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => Some("ping"),
        _ => None,
    }
}

fn safe_css(selectors: impl IntoIterator<Item = String>, page: &Url) -> String {
    let mut selectors: Vec<_> = selectors.into_iter().collect();
    selectors.sort_unstable();
    selectors.dedup();
    let mut css = String::new();
    // The list compiler already restricts selectors to ordinary ad elements.
    // Defense in depth: never hide a page root, form, media or access/error
    // notice, or an ancestor containing those elements. Keep all YouTube player
    // descendants under the audited built-in player policy instead.
    let youtube = page
        .host_str()
        .is_some_and(|h| super::matches_host(h, "youtube.com"));
    let guard = ":not(:is(html,body,form,input,select,textarea,video,audio,[role='alert'],[role='dialog'],[role='alertdialog'],.ytp-error)):not(:has(:is(form,input,select,textarea,video,audio,[role='alert'],[role='dialog'],[role='alertdialog'],.ytp-error)))";
    let player_guard = if youtube {
        ":not(:is(#movie_player,#movie_player *)):not(:has(#movie_player))"
    } else {
        ""
    };
    for selector in selectors {
        let selector = selector.trim();
        if selector.is_empty()
            || selector.len() > MAX_SELECTOR
            || selector.contains(['{', '}', ';', '\0', '\r', '\n'])
            || selector.starts_with('@')
            || [
                "*", "html", "body", "div", "span", "main", "section", "article",
            ]
            .iter()
            .any(|reserved| selector.eq_ignore_ascii_case(reserved))
        {
            continue;
        }
        let tail = "{display:none!important}\n";
        let len = 5 + selector.len() + guard.len() + player_guard.len() + tail.len();
        if css.len() + len > MAX_CSS {
            break;
        }
        css.push_str(":is(");
        css.push_str(selector);
        css.push(')');
        css.push_str(guard);
        css.push_str(player_guard);
        css.push_str(tail);
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;
    fn synthetic(text: &str) -> ListEngine {
        let mut set = FilterSet::new(false);
        set.add_filter_list(text.to_owned(), ParseOptions::default());
        ListEngine {
            engine: Engine::new_with_filter_set(set),
            versions: Vec::new(),
        }
    }
    #[test]
    fn matcher_respects_context_source_methods_and_legacy_exceptions() {
        let e = synthetic(
            "||ads.example.net^$script,third-party\n@@||ads.example.net/keep.js$script,domain=example.org\n||metrics.example.net^$xmlhttprequest,ping\n||shared.example.net^$media\n",
        );
        let page = Url::parse("https://news.example.org").unwrap();
        let ads = Url::parse("https://ads.example.net/a.js").unwrap();
        let keep = Url::parse("https://ads.example.net/keep.js").unwrap();
        assert!(
            e.reason(
                &ads,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "GET",
                None
            )
            .is_some()
        );
        assert!(
            e.reason(
                &keep,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "GET",
                Some("legacy")
            )
            .is_none()
        );
        assert!(
            e.reason(
                &ads,
                &Url::parse("https://www.example.net").unwrap(),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "GET",
                None
            )
            .is_none()
        );
        assert!(
            e.reason(
                &ads,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "DELETE",
                None
            )
            .is_none()
        );
        let tracker = Url::parse("https://metrics.example.net/beacon").unwrap();
        assert!(
            e.reason(
                &tracker,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
                "POST",
                None
            )
            .is_some()
        );
        assert!(
            e.reason(
                &tracker,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
                "POST",
                None
            )
            .is_some()
        );
        for kind in [
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
        ] {
            assert!(e.reason(&ads, &page, kind, "GET", Some("legacy")).is_none());
        }
    }
    #[test]
    fn cosmetic_selector_safety_and_generic_exceptions() {
        let e = synthetic(
            "news.example.org##.site-promo\n##.ad-banner\n##.keep\nnews.example.org#@#.keep\n@@||safe.example.org^$generichide",
        );
        let page = Url::parse("https://news.example.org").unwrap();
        let plan = e.cosmetics(&page);
        assert!(
            plan.css.contains(".site-promo")
                && !plan.generichide
                && plan.exceptions.contains(".keep")
        );
        let generic = e.generic_css(
            &page,
            &["ad-banner".into(), "keep".into()],
            &[],
            &plan.exceptions,
        );
        assert!(generic.contains(".ad-banner") && !generic.contains(".keep"));
        assert!(
            e.cosmetics(&Url::parse("https://safe.example.org").unwrap())
                .generichide
        );
        // Each SPA URL carries its own exact exceptions, no retained cache.
        let next = Url::parse("https://other.example.org/watch").unwrap();
        let next_plan = e.cosmetics(&next);
        assert!(
            e.generic_css(&next, &["keep".into()], &[], &next_plan.exceptions)
                .contains(".keep")
        );
        let yt = Url::parse("https://www.youtube.com/watch?v=synthetic").unwrap();
        let guarded = safe_css(
            vec![
                ".ad-slot".into(),
                "*".into(),
                "body".into(),
                ".bad{color:red}".into(),
            ],
            &yt,
        );
        assert!(
            guarded.contains(".ad-slot")
                && guarded.contains("#movie_player")
                && guarded.contains("[role='alert']")
        );
        assert!(!guarded.contains(".bad") && !guarded.contains(":is(*)"));
    }
    #[test]
    fn verified_vetted_data_loads_and_blocks_a_tracker() {
        let e = ListEngine::read_at(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let page = Url::parse("https://news.example.org/").unwrap();
        let tracker = Url::parse("https://www.google-analytics.com/analytics.js").unwrap();
        assert_eq!(e.versions.len(), 2);
        assert!(
            e.reason(
                &tracker,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "GET",
                None
            )
            .is_some()
        );
        let ordinary = Url::parse("https://news.example.org/content.js").unwrap();
        assert!(
            e.reason(
                &ordinary,
                &page,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                "GET",
                None
            )
            .is_none()
        );
    }
    #[test]
    fn missing_or_changed_data_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        assert!(ListEngine::read_at(root.path()).is_err());
        let dir = root.path().join("resources/adblock");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sources.json"), "{} ").unwrap();
        assert!(ListEngine::read_at(root.path()).is_err());
    }
}
