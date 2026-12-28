use std::path::Path;

use crate::ServiceError;

#[cfg(any(target_os = "linux", test))]
pub(crate) fn systemd(executable: &Path, working_directory: &Path) -> Result<String, ServiceError> {
    let executable = path(executable)?;
    let working_directory = path(working_directory)?;
    Ok(format!(
        "[Unit]\n\
Description={}\n\
After=network-online.target\n\
Wants=network-online.target\n\n\
[Service]\n\
Type=simple\n\
WorkingDirectory={}\n\
ExecStart={} --system daemon\n\
Restart=on-failure\n\
RestartSec=5\n\
TimeoutStopSec=20\n\
StateDirectory=sempre\n\
StateDirectoryMode=0700\n\
LogsDirectory=sempre\n\
LogsDirectoryMode=0700\n\
RuntimeDirectory=sempre\n\
RuntimeDirectoryMode=0700\n\n\
[Install]\n\
WantedBy=multi-user.target\n",
        crate::DESCRIPTION,
        systemd_path(working_directory),
        systemd_quote(executable),
    ))
}

/// Renders the procd script. A restart replaces the daemon without running
/// `stop_service`, so traffic stays captured while the daemon comes back; only an
/// explicit stop asks the daemon to withdraw its rules. Network and shaping changes reload
/// the service because they decide the capture interfaces and the offload choice.
#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn procd(executable: &Path, working_directory: &Path) -> Result<String, ServiceError> {
    let executable = shell_quote(path(executable)?);
    let working_directory = shell_quote(path(working_directory)?);
    Ok(format!(
        "#!/bin/sh /etc/rc.common\n\
START=99\n\
STOP=10\n\
USE_PROCD=1\n\n\
start_service() {{\n\
\tmkdir -p {working_directory}\n\
\tprocd_open_instance\n\
\tprocd_set_param command {executable} --system daemon\n\
\tprocd_set_param respawn 3600 5 0\n\
\tprocd_set_param term_timeout 20\n\
\tprocd_set_param stderr 1\n\
\tprocd_close_instance\n\
}}\n\n\
stop_service() {{\n\
\t{executable} --system release-capture\n\
}}\n\n\
restart() {{\n\
\tprocd_lock\n\
\tprocd_kill \"$(basename \"${{basescript:-$initscript}}\")\"\n\
\tstart\n\
}}\n\n\
reload_service() {{\n\
\trestart\n\
}}\n\n\
service_triggers() {{\n\
\tprocd_add_reload_trigger network sqm qos\n\
}}\n",
    ))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn openwrt_keep(
    executable: &Path,
    working_directory: &Path,
    rom_packaged: bool,
) -> Result<String, ServiceError> {
    let executable = path(executable)?;
    let home = path(working_directory)?.trim_end_matches('/');
    let mut lines = vec![
        format!("{home}/state.json"),
        format!("{home}/web.json"),
        format!("{home}/capture.json"),
        format!("{home}/cn_ip.txt"),
        format!("{home}/dns.json"),
        format!("{home}/network.json"),
        format!("{home}/storage.json"),
        format!("{home}/traffic-settings.json"),
        format!("{home}/fetch-proxies.json"),
        format!("{home}/service-update.json"),
        format!("{home}/firewall.include"),
        format!("{home}/subscriptions"),
        format!("{home}/configs"),
        format!("{home}/core-data"),
    ];
    if !rom_packaged {
        lines.extend([
            executable.to_owned(),
            format!("{home}/sing-box"),
            format!("{home}/cores"),
            format!("{home}/ui"),
            "/etc/init.d/sempre".into(),
            "/etc/rc.d/S99sempre".into(),
            "/etc/rc.d/K10sempre".into(),
        ]);
    }
    lines.push(String::new());
    Ok(lines.join("\n"))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn launchd(executable: &Path, working_directory: &Path) -> Result<String, ServiceError> {
    let executable = xml_escape(path(executable)?);
    let working_directory = xml_escape(path(working_directory)?);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key><string>io.github.tinymins.sempre</string>\n\
  <key>ServiceDescription</key><string>{}</string>\n\
  <key>ProgramArguments</key>\n\
  <array><string>{executable}</string><string>--system</string><string>daemon</string></array>\n\
  <key>WorkingDirectory</key><string>{working_directory}</string>\n\
  <key>RunAtLoad</key><true/>\n\
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n\
  <key>ProcessType</key><string>Background</string>\n\
  <key>ThrottleInterval</key><integer>5</integer>\n\
</dict>\n\
</plist>\n",
        crate::DESCRIPTION,
    ))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn path(value: &Path) -> Result<&str, ServiceError> {
    if !value.is_absolute() {
        return Err(ServiceError::InvalidPath(value.display().to_string()));
    }
    let value = value
        .to_str()
        .ok_or_else(|| ServiceError::InvalidPath(value.display().to_string()))?;
    if value.contains(['\0', '\r', '\n']) {
        return Err(ServiceError::InvalidPath(value.into()));
    }
    Ok(value)
}

#[cfg(any(target_os = "linux", test))]
fn systemd_quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('%', "%%")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

#[cfg(any(target_os = "linux", test))]
fn systemd_path(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'%' => "%%".into(),
            b'/' | b'-' | b'_' | b'.' | b':' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => {
                char::from(byte).to_string()
            }
            _ => format!("\\x{byte:02x}"),
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
