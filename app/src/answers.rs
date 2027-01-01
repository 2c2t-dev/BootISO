//! `autounattend.xml`: what Windows Setup must not ask or refuse. Microsoft's own mechanism.
//! Nothing here chooses a disk or erases one: that stays in the hands of the user.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// Install on a PC without TPM 2.0 or Secure Boot.
    pub old_pc: bool,
    /// Allow a local account.
    pub local_account: bool,
    /// Refuse optional data collection.
    pub privacy: bool,
}

/// `None` when nothing was asked for: the key then holds exactly what Microsoft publishes.
pub fn xml(c: Choices) -> Option<String> {
    let mut passes = String::new();
    let component = |name: &str, body: &str| {
        ["amd64", "x86", "arm64"]
            .map(|arch| {
                format!(
                    r#"<component name="{name}" processorArchitecture="{arch}" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">{body}</component>"#
                )
            })
            .concat()
    };
    let commands = |list: &[String]| -> String {
        let all: String = (1..)
            .zip(list)
            .map(|(i, c)| format!(r#"<RunSynchronousCommand wcm:action="add"><Order>{i}</Order><Path>{c}</Path></RunSynchronousCommand>"#))
            .collect();
        format!("<RunSynchronous>{all}</RunSynchronous>")
    };
    let set = |key: &str, name: &str| format!(r"reg add HKLM\{key} /v {name} /t REG_DWORD /d 1 /f");
    if c.old_pc {
        let list = ["BypassTPMCheck", "BypassSecureBootCheck", "BypassRAMCheck"].map(|n| set(r"SYSTEM\Setup\LabConfig", n));
        // Setup refuses this pass without a product key. Left empty, it asks which edition to install.
        let body = format!("<UserData><ProductKey><Key /></ProductKey></UserData>{}", commands(&list));
        passes += &format!(r#"<settings pass="windowsPE">{}</settings>"#, component("Microsoft-Windows-Setup", &body));
    }
    if c.local_account {
        let list = [set(r"SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE", "BypassNRO")];
        passes += &format!(r#"<settings pass="specialize">{}</settings>"#, component("Microsoft-Windows-Deployment", &commands(&list)));
    }
    if c.local_account || c.privacy {
        let account = if c.local_account { "<HideOnlineAccountScreens>true</HideOnlineAccountScreens>" } else { "" };
        let privacy = if c.privacy { "<ProtectYourPC>3</ProtectYourPC>" } else { "" };
        let body = format!("<OOBE>{account}{privacy}</OOBE>");
        passes += &format!(r#"<settings pass="oobeSystem">{}</settings>"#, component("Microsoft-Windows-Shell-Setup", &body));
    }
    (!passes.is_empty()).then(|| {
        format!(r#"<?xml version="1.0" encoding="utf-8"?><unattend xmlns="urn:schemas-microsoft-com:unattend">{passes}</unattend>"#)
    })
}
