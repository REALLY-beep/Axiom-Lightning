//! Windows Installer owns registered copies. Never service a portable copy
//! simply because the user also installed Lightning elsewhere.
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use windows::Win32::{
    Foundation::{
        ERROR_NO_MORE_ITEMS, ERROR_SUCCESS_REBOOT_INITIATED, ERROR_SUCCESS_REBOOT_REQUIRED,
    },
    System::ApplicationInstallationAndServicing::{
        INSTALLSTATE_DEFAULT, INSTALLUILEVEL_NONE, MSIDBOPEN_READONLY, MSIHANDLE, MsiCloseHandle,
        MsiDatabaseOpenViewW, MsiEnumRelatedProductsW, MsiGetProductInfoW,
        MsiGetSummaryInformationW, MsiInstallProductW, MsiOpenDatabaseW, MsiQueryProductStateW,
        MsiRecordGetStringW, MsiSetInternalUI, MsiSummaryInfoGetPropertyW, MsiViewExecute,
        MsiViewFetch,
    },
};
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

const UPGRADE_CODE: &str = "{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}";
const MAX_PRODUCTS: u32 = 64;
pub(super) const LOCATION_ERROR: &str = "Не удалось однозначно определить каталог зарегистрированного Lightning. Запустите проверенный новый MSI поверх старой установки (удалять браузер и профиль не нужно).";

#[derive(Debug)]
struct Registration {
    product_code: String,
    exe: PathBuf,
}

pub(super) fn installed_here() -> Result<bool> {
    manages(&std::env::current_exe()?)
}

pub(super) fn manages(target: &Path) -> Result<bool> {
    Ok(registered_at(target)?.is_some())
}

fn registered_at(target: &Path) -> Result<Option<String>> {
    let target = target.canonicalize().context(LOCATION_ERROR)?;
    let registered = registrations()?;
    Ok(select_registration(&target, &registered)?.map(|item| item.product_code.clone()))
}

fn select_registration<'a>(
    target: &Path,
    registered: &'a [Registration],
) -> Result<Option<&'a Registration>> {
    let matching = registered.iter().find(|item| item.exe == target);
    // Major upgrades remove related products. A match plus another registered
    // product would risk modifying a copy not owned by this browser.
    ensure!(
        matching.is_none() || registered.len() == 1,
        "{LOCATION_ERROR}"
    );
    Ok(matching)
}

fn valid_product_code(s: &str) -> bool {
    s.len() == 38
        && s.bytes().enumerate().all(|(i, c)| match i {
            0 => c == b'{',
            37 => c == b'}',
            9 | 14 | 19 | 24 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
        && !s.eq_ignore_ascii_case("{00000000-0000-0000-0000-000000000000}")
}

fn product_info(product: &str, key: PCWSTR) -> Result<String> {
    let product = HSTRING::from(product);
    let mut value = vec![0u16; 32768];
    let mut len = value.len() as u32;
    // SAFETY: value and length are writable and include room for a NUL.
    let status = unsafe {
        MsiGetProductInfoW(
            &product,
            key,
            Some(PWSTR(value.as_mut_ptr())),
            Some(&mut len),
        )
    };
    ensure!(
        status == 0 && (len as usize) < value.len(),
        "Windows Installer: код {status}"
    );
    Ok(String::from_utf16(&value[..len as usize])?)
}

fn registrations() -> Result<Vec<Registration>> {
    let mut result = Vec::new();
    let family = HSTRING::from(UPGRADE_CODE);
    for index in 0..=MAX_PRODUCTS {
        let mut product = [0u16; 39];
        // SAFETY: a ProductCode has 38 characters plus its NUL terminator.
        let status =
            unsafe { MsiEnumRelatedProductsW(&family, None, index, PWSTR(product.as_mut_ptr())) };
        if status == ERROR_NO_MORE_ITEMS.0 {
            return Ok(result);
        }
        ensure!(
            status == 0 && index < MAX_PRODUCTS,
            "{LOCATION_ERROR} Код MSI: {status}."
        );
        let product = String::from_utf16(&product[..38]).context(LOCATION_ERROR)?;
        ensure!(valid_product_code(&product), "{LOCATION_ERROR}");
        // Only a fully installed product with an exact location can establish
        // ownership. 0.2.0 did not record ARPINSTALLLOCATION, and public
        // INSTALLDIR could override its default. Do not guess from shortcuts
        // or turn such a registered browser into a portable EXE.
        let name = HSTRING::from(product.as_str());
        // SAFETY: name is a NUL-terminated ProductCode valid for this call.
        let state = unsafe { MsiQueryProductStateW(&name) };
        ensure!(state == INSTALLSTATE_DEFAULT, "{LOCATION_ERROR}");
        let folder = product_info(&product, w!("InstallLocation")).context(LOCATION_ERROR)?;
        let folder = Path::new(&folder);
        ensure!(folder.is_absolute(), "{LOCATION_ERROR}");
        let exe = folder
            .join("axiom-lightning.exe")
            .canonicalize()
            .context(LOCATION_ERROR)?;
        ensure!(exe.is_file(), "{LOCATION_ERROR}");
        result.push(Registration {
            product_code: product,
            exe,
        });
    }
    anyhow::bail!("{LOCATION_ERROR}")
}

struct Handle(MSIHANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each successful native open returns an owned MSI handle.
        unsafe {
            let _ = MsiCloseHandle(self.0);
        }
    }
}

fn msi_ok(status: u32, action: &str) -> Result<()> {
    ensure!(status == 0, "Windows Installer: {action}, код {status}");
    Ok(())
}

fn db_property_optional(db: &Handle, property: &str) -> Result<Option<String>> {
    // Property names originate only from fixed constants in validate_package.
    let query = HSTRING::from(format!(
        "SELECT `Value` FROM `Property` WHERE `Property` = '{property}'"
    ));
    let mut view = MSIHANDLE(0);
    // SAFETY: native handle outputs and query stay valid, handle closes on Drop.
    unsafe {
        msi_ok(
            MsiDatabaseOpenViewW(db.0, &query, &mut view),
            "прочитать свойства",
        )?;
        let view = Handle(view);
        msi_ok(MsiViewExecute(view.0, MSIHANDLE(0)), "прочитать свойства")?;
        let mut row = MSIHANDLE(0);
        let status = MsiViewFetch(view.0, &mut row);
        if status == ERROR_NO_MORE_ITEMS.0 {
            return Ok(None);
        }
        msi_ok(status, "прочитать свойство")?;
        let row = Handle(row);
        let mut value = [0u16; 512];
        let mut len = value.len() as u32;
        msi_ok(
            MsiRecordGetStringW(row.0, 1, Some(PWSTR(value.as_mut_ptr())), Some(&mut len)),
            "прочитать значение",
        )?;
        ensure!((len as usize) < value.len(), "Неверные свойства MSI");
        Ok(Some(String::from_utf16(&value[..len as usize])?))
    }
}

fn db_property(db: &Handle, property: &str) -> Result<String> {
    db_property_optional(db, property)?.context("В MSI нет обязательного свойства")
}

fn db_template(db: &Handle) -> Result<String> {
    let mut summary = MSIHANDLE(0);
    // SAFETY: readonly metadata, bounded writable buffers; owned handle closes
    // when the function returns.
    unsafe {
        msi_ok(
            MsiGetSummaryInformationW(db.0, PCWSTR::null(), 0, &mut summary),
            "прочитать платформу MSI",
        )?;
        let summary = Handle(summary);
        let mut kind = 0;
        let mut number = 0;
        let mut value = [0u16; 256];
        let mut len = value.len() as u32;
        msi_ok(
            MsiSummaryInfoGetPropertyW(
                summary.0,
                7,
                &mut kind,
                &mut number,
                None,
                Some(PWSTR(value.as_mut_ptr())),
                Some(&mut len),
            ),
            "прочитать платформу MSI",
        )?;
        // PID_TEMPLATE is VT_LPSTR (30); Windows supplies UTF-16 to the W API.
        ensure!(
            kind == 30 && (len as usize) < value.len(),
            "Неверная платформа MSI"
        );
        Ok(String::from_utf16(&value[..len as usize])?)
    }
}

fn open_database(path: &Path) -> Result<Handle> {
    let path = HSTRING::from(path.as_os_str());
    let mut db = MSIHANDLE(0);
    // SAFETY: read-only database open; the resulting handle is owned by db.
    unsafe {
        msi_ok(
            MsiOpenDatabaseW(&path, MSIDBOPEN_READONLY, &mut db),
            "открыть MSI",
        )?;
    }
    Ok(Handle(db))
}

#[derive(Debug)]
pub(super) struct Registered {
    pub product_code: String,
    pub version: String,
}

/// Read only the exact related product's metadata after the caller needs the
/// registered release identity (e.g. explicit update or repair).
pub(super) fn registered(target: &Path) -> Result<Option<Registered>> {
    let Some(product_code) = registered_at(target)? else {
        return Ok(None);
    };
    let numeric = product_info(&product_code, w!("VersionString")).context(LOCATION_ERROR)?;
    ensure!(
        super::parse_version(&numeric).is_some_and(|v| !v.is_prerelease()),
        "{LOCATION_ERROR}"
    );
    let cached = product_info(&product_code, w!("LocalPackage")).context(LOCATION_ERROR)?;
    let cached = Path::new(&cached);
    ensure!(cached.is_absolute(), "{LOCATION_ERROR}");
    let db = open_database(cached).context(LOCATION_ERROR)?;
    ensure!(
        db_property(&db, "ProductCode")?.eq_ignore_ascii_case(&product_code)
            && db_property(&db, "UpgradeCode")?.eq_ignore_ascii_case(UPGRADE_CODE)
            && db_property(&db, "ProductName")? == "Axiom Lightning"
            && db_property(&db, "ProductVersion")? == numeric,
        "{LOCATION_ERROR}"
    );
    // Earlier stable MSI builds did not contain this custom property. A
    // prerelease MSI does, and must agree with the numeric registry version.
    let version = db_property_optional(&db, "FullVersion")?.unwrap_or(numeric.clone());
    ensure!(
        super::parse_version(&version).is_some()
            && version.split('-').next() == Some(numeric.as_str()),
        "{LOCATION_ERROR}"
    );
    Ok(Some(Registered {
        product_code,
        version,
    }))
}

#[derive(Debug)]
pub(super) struct Identity {
    pub product_code: String,
}

/// Only call for a publisher-verified, locally staged, pinned candidate.
/// Open in read-only mode. No custom action or installation is executed.
pub(super) fn validate_package(path: &Path, version: &str) -> Result<Identity> {
    ensure!(
        super::parse_version(version).is_some(),
        "Неверная версия MSI"
    );
    let numeric = version.split('-').next().unwrap_or_default();
    let db = open_database(path)?;
    ensure!(
        db_property(&db, "ProductName")? == "Axiom Lightning",
        "Другой продукт MSI"
    );
    ensure!(
        db_property(&db, "UpgradeCode")?.eq_ignore_ascii_case(UPGRADE_CODE),
        "Другой канал MSI"
    );
    ensure!(
        db_property(&db, "ProductVersion")? == numeric
            && db_property(&db, "FullVersion")? == version,
        "Версия MSI не совпадает с обновлением"
    );
    let template = db_template(&db)?;
    ensure!(
        template
            .split_once(';')
            .is_some_and(|(platform, _)| platform.eq_ignore_ascii_case("x64")),
        "Ожидается MSI для Windows x64"
    );
    let product_code = db_property(&db, "ProductCode")?;
    ensure!(
        valid_product_code(&product_code),
        "Неверный код продукта MSI"
    );
    Ok(Identity { product_code })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstallStatus {
    Installed,
    RestartRequired,
}

fn install_status(status: u32) -> Result<InstallStatus> {
    match status {
        0 => Ok(InstallStatus::Installed),
        x if x == ERROR_SUCCESS_REBOOT_REQUIRED.0 || x == ERROR_SUCCESS_REBOOT_INITIATED.0 => {
            Ok(InstallStatus::RestartRequired)
        }
        _ => anyhow::bail!(
            "Установщик Windows вернул код {status}. Проверьте другие запущенные копии браузера."
        ),
    }
}

fn repair_mode(
    old: &Registered,
    candidate: &Identity,
    version: &str,
    repair: bool,
) -> Result<bool> {
    let same_product = candidate
        .product_code
        .eq_ignore_ascii_case(&old.product_code);
    let current =
        super::parse_version(&old.version).context("Неверная зарегистрированная версия")?;
    let next = super::parse_version(version).context("Неверная версия MSI")?;
    if same_product {
        ensure!(
            repair && current == next,
            "Повторная установка той же версии разрешена только для явного восстановления."
        );
    } else {
        ensure!(
            next > current,
            "Зарегистрированная версия не старее обновления. Понижение версии запрещено."
        );
    }
    Ok(same_product)
}

pub(super) fn install(
    target: &Path,
    path: &Path,
    version: &str,
    repair: bool,
) -> Result<InstallStatus> {
    let old = registered(target)?.context("Место установки изменилось")?;
    let candidate = validate_package(path, version)?;
    let same_product = repair_mode(&old, &candidate, version, repair)?;
    let folder = target
        .parent()
        .and_then(Path::to_str)
        .context("Неверный путь установки")?;
    ensure!(
        !folder.contains(['"', '\n', '\r']),
        "Неверный путь установки"
    );
    let package = HSTRING::from(path.as_os_str());
    let reinstall = if same_product {
        // Explicit repair. Overwrite authenticated shipped files even when
        // the existing unversioned document has local changes.
        " REINSTALL=ALL REINSTALLMODE=vamus"
    } else {
        ""
    };
    let options = HSTRING::from(format!(
        "REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=Disable INSTALLDIR=\"{folder}\"{reinstall}"
    ));
    // SAFETY: dedicated helper, not a running WebView process. Only a staged,
    // pinned, verified publisher MSI with the expected identity is accepted.
    let status = unsafe {
        let old_ui = MsiSetInternalUI(INSTALLUILEVEL_NONE, None);
        let status = MsiInstallProductW(&package, &options);
        MsiSetInternalUI(old_ui, None);
        status
    };
    let status = install_status(status)?;
    if status == InstallStatus::Installed {
        // After the Windows Installer transaction, require that the registered
        // product actually changed at the selected location. The caller also
        // verifies every shipped file against the signed release manifest.
        ensure!(
            registered(target)?.is_some_and(|actual| actual
                .product_code
                .eq_ignore_ascii_case(&candidate.product_code)
                && actual.version == version),
            "Windows Installer завершил установку, но регистрация новой версии не подтверждена. Запустите проверенный MSI для восстановления."
        );
    }
    // 3010 (and unexpected 1641) are success-with-restart outcomes. Files and
    // registry can be pending; do not claim they are ready or start the EXE.
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_portable_copy_is_not_the_registered_installation() -> Result<()> {
        let a = PathBuf::from(r"C:\Apps\Lightning\axiom-lightning.exe");
        let b = PathBuf::from(r"D:\portable\axiom-lightning.exe");
        let registration = Registration {
            product_code: "{11111111-1111-1111-1111-111111111111}".into(),
            exe: a.clone(),
        };
        assert!(select_registration(&b, std::slice::from_ref(&registration))?.is_none());
        assert!(select_registration(&a, std::slice::from_ref(&registration))?.is_some());
        let other = Registration {
            product_code: "{22222222-2222-2222-2222-222222222222}".into(),
            exe: b,
        };
        assert!(select_registration(&a, &[registration, other]).is_err());
        assert!(select_registration(&a, &[])?.is_none());
        Ok(())
    }

    #[test]
    fn product_codes_must_be_nonzero_guid() {
        assert!(valid_product_code("{12AB3456-7890-abcd-1234-567890abcdef}"));
        assert!(!valid_product_code(
            "{00000000-0000-0000-0000-000000000000}"
        ));
        assert!(!valid_product_code(
            "{12AB3456-7890-abcz-1234-567890abcdef}"
        ));
        assert!(!valid_product_code("../../not-a-product"));
    }

    #[test]
    fn major_upgrade_and_explicit_repair_respect_full_semver() -> Result<()> {
        let old = Registered {
            product_code: "{11111111-1111-1111-1111-111111111111}".into(),
            version: "0.3.0-beta.1".into(),
        };
        let same = Identity {
            product_code: old.product_code.clone(),
        };
        let other = Identity {
            product_code: "{22222222-2222-2222-2222-222222222222}".into(),
        };
        assert!(repair_mode(&old, &same, "0.3.0-beta.1", false).is_err());
        assert!(repair_mode(&old, &same, "0.3.0-beta.1", true)?);
        assert!(repair_mode(&old, &same, "0.3.0-beta.2", true).is_err());
        assert!(!repair_mode(&old, &other, "0.3.0-beta.2", false)?);
        assert!(repair_mode(&old, &other, "0.3.0-beta.1", true).is_err());
        let stable = Registered {
            version: "0.3.0".into(),
            ..old
        };
        assert!(repair_mode(&stable, &other, "0.3.0-beta.2", false).is_err());
        Ok(())
    }

    #[test]
    fn msi_success_reboot_codes_are_not_failures() -> Result<()> {
        assert_eq!(install_status(0)?, InstallStatus::Installed);
        assert_eq!(install_status(3010)?, InstallStatus::RestartRequired);
        assert_eq!(install_status(1641)?, InstallStatus::RestartRequired);
        assert!(install_status(1603).is_err());
        Ok(())
    }
}
