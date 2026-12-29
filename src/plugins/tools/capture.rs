//! Full main-document capture, including pixels below the viewport.
//! No remote debugging port, clipboard, browser UI or other windows.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::Write,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_core::PWSTR;

const MAX_AXIS: u32 = 16_384;
const MAX_AREA: u64 = 20_000_000;
const MAX_BYTES: usize = 96 * 1024 * 1024;
static BUSY: AtomicBool = AtomicBool::new(false);
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}
fn dimensions(w: f64, h: f64) -> Result<(u32, u32)> {
    let (width, height) = (w.ceil() as u32, h.ceil() as u32);
    ensure!(
        (1..=MAX_AXIS).contains(&width)
            && (1..=MAX_AXIS).contains(&height)
            && u64::from(width) * u64::from(height) <= MAX_AREA,
        "Слишком большая страница"
    );
    Ok((width, height))
}
fn layout(raw: &str) -> Result<(u32, u32)> {
    let metrics: Value = serde_json::from_str(raw)?;
    let size = &metrics["cssContentSize"];
    dimensions(
        size["width"].as_f64().context("width")?,
        size["height"].as_f64().context("height")?,
    )
}

fn save(dir: &Path, raw: &str) -> Result<()> {
    ensure!(
        raw.len() <= MAX_BYTES * 4 / 3 + 1024,
        "Размер снимка превышен"
    );
    #[derive(serde::Deserialize)]
    struct Screenshot<'a> {
        data: &'a str,
    }
    let shot: Screenshot<'_> = serde_json::from_str(raw)?;
    let png = STANDARD.decode(shot.data)?;
    ensure!(
        png.len() >= 24
            && png.len() <= MAX_BYTES
            && png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
        "Некорректное изображение"
    );
    let width = u32::from_be_bytes(png[16..20].try_into()?);
    let height = u32::from_be_bytes(png[20..24].try_into()?);
    dimensions(width.into(), height.into())?;
    fs::create_dir_all(dir)?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let path = dir.join(format!("Lightning-{timestamp}.png"));
    let mut f = fs::File::create_new(&path)?;
    if let Err(err) = f.write_all(&png).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&path);
        return Err(err.into());
    }
    Ok(())
}

fn current(core: &ICoreWebView2, expected: &str) -> bool {
    let mut url = PWSTR::null();
    // SAFETY: the pointer is allocated by WebView2, take_pwstr releases it.
    (unsafe { core.Source(&mut url).is_ok() }) && webview2_com::take_pwstr(url) == expected
}

pub(super) fn start(view: &WebView, dir: &Path) -> Result<()> {
    let url = view.url()?;
    ensure!(crate::security::valid_url(&url), "Откройте веб-страницу");
    ensure!(
        !BUSY.swap(true, Ordering::AcqRel),
        "Создание снимка уже начато"
    );
    let guard = Guard;
    let dir = dir.to_owned();
    let core = view.webview();
    let target = core.clone();
    let response = notify();
    cdp(&core, "Page.getLayoutMetrics", json!({}), move |result| {
        let Ok((width, height)) = result.and_then(|raw| layout(&raw)) else {
            response("Страница недоступна или больше 20 Мп либо 16 384 пикселей по стороне");
            return;
        };
        if !current(&target, &url) {
            response("Страница изменилась, повторите снимок");
            return;
        }
        let args = json!({"format":"png","fromSurface":true,"captureBeyondViewport":true,
            "clip":{"x":0,"y":0,"width":width,"height":height,"scale":1}});
        let page = target.clone();
        let done = response.clone();
        if cdp(&target, "Page.captureScreenshot", args, move |result| {
            if !current(&page, &url) {
                done("Страница изменилась, повторите снимок");
                return;
            }
            let saved = done.clone();
            if std::thread::Builder::new()
                .name("lightning-png".into())
                .spawn(move || {
                    let _guard = guard;
                    if result.and_then(|raw| save(&dir, &raw)).is_ok() {
                        saved("Снимок страницы сохранён в папке загрузок");
                    } else {
                        saved(
                            "Не удалось сохранить PNG. Проверьте размер страницы и папку загрузок",
                        );
                    }
                })
                .is_err()
            {
                done("Не удалось начать сохранение снимка");
            }
        })
        .is_err()
        {
            response("WebView2 не смог создать снимок");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_guard() {
        assert_eq!(
            layout(r#"{"cssContentSize":{"width":801.25,"height":3360}}"#).unwrap(),
            (802, 3360)
        );
        assert!(layout("{}").is_err());
        for (w, h) in [(0., 1.), (2048., 16384.), (1., 16385.), (f64::NAN, 60.)] {
            assert!(dimensions(w, h).is_err());
        }
        let temp = tempfile::tempdir().unwrap();
        assert!(save(temp.path(), r#"{"data":"aQ=="}"#).is_err());
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }
}
