//! Windows Installer owns registered copies. Never service a portable copy
//! simply because the user also installed Lightning elsewhere.
use anyhow::{Context, Result, ensure};
use std::path::Path;
use windows::Win32::System::ApplicationInstallationAndServicing::{
    INSTALLUILEVEL_NONE, MsiEnumRelatedProductsW, MsiGetProductInfoW, MsiInstallProductW,
    MsiSetInternalUI,
};
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

pub(super) fn installed_here() -> bool {
    std::env::current_exe().is_ok_and(|exe| manages(&exe))
}

pub(super) fn manages(target: &Path) -> bool {
    let Ok(target) = target.canonicalize() else {
        return false;
    };
    for index in 0..64 {
        let mut product = [0u16; 39];
        let mut location = [0u16; 32768];
        let mut len = location.len() as u32;
        // SAFETY: buffers include space for terminating NULs. Product codes
        // have 38 characters and the location buffer length is given in WCHARs.
        unsafe {
            if MsiEnumRelatedProductsW(
                w!("{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}"),
                None,
                index,
                PWSTR(product.as_mut_ptr()),
            ) != 0
            {
                break;
            }
            if MsiGetProductInfoW(
                PCWSTR(product.as_ptr()),
                w!("InstallLocation"),
                Some(PWSTR(location.as_mut_ptr())),
                Some(&mut len),
            ) != 0
                || len == 0
                || len as usize >= location.len()
            {
                continue;
            }
        }
        let Ok(folder) = String::from_utf16(&location[..len as usize]) else {
            continue;
        };
        if Path::new(&folder)
            .join("axiom-lightning.exe")
            .canonicalize()
            .is_ok_and(|path| path == target)
        {
            return true;
        }
    }
    false
}

pub(super) fn install(target: &Path, path: &Path) -> Result<()> {
    ensure!(manages(target), "Место установки изменилось");
    let folder = target
        .parent()
        .and_then(Path::to_str)
        .context("Неверный путь установки")?;
    ensure!(
        !folder.contains(['"', '\n', '\r']),
        "Неверный путь установки"
    );
    let package = HSTRING::from(path.as_os_str());
    let options = HSTRING::from(format!(
        "REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=Disable INSTALLDIR=\"{folder}\""
    ));
    // SAFETY: this is the dedicated helper, not a running WebView process.
    // Only a locally staged, pinned and reverified publisher MSI is accepted.
    let status = unsafe {
        let old = MsiSetInternalUI(INSTALLUILEVEL_NONE, None);
        let status = MsiInstallProductW(&package, &options);
        MsiSetInternalUI(old, None);
        status
    };
    ensure!(
        status == 0,
        "Установщик Windows вернул код {status}. Проверьте другие запущенные копии браузера."
    );
    Ok(())
}
