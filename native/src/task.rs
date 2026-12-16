use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
};

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn sid() -> io::Result<String> {
    // whoami uses Windows token information and CSV keeps this independent of
    // the machine's display language. The SID contains only ASCII.
    let output = system_command("whoami.exe")?
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(0x0800_0000)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other("Could not get the current user SID"));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let sid = text
        .trim()
        .rsplit(',')
        .next()
        .unwrap_or("")
        .trim_matches('"');
    if !sid.starts_with("S-1-")
        || sid.len() <= 4
        || !sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-')
    {
        return Err(io::Error::other("Invalid user SID"));
    }
    Ok(sid.to_owned())
}

pub(crate) fn system_command(binary: &str) -> io::Result<Command> {
    let api = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| io::Error::other("Windows directory is unavailable"))?
        .join("System32")
        .join(binary);
    let mut command = Command::new(api);
    command.creation_flags(0x0800_0000);
    Ok(command)
}

fn definition(sid: &str, executable: &Path) -> io::Result<String> {
    let exe = escape(&executable.to_string_lossy());
    let xml = format!(
        r#"<?xml version="1.0"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <EventTrigger>
      <Enabled>true</Enabled>
      <Subscription><![CDATA[<QueryList><Query Id="0" Path="Microsoft-Windows-AppModel-Runtime/Admin"><Select Path="Microsoft-Windows-AppModel-Runtime/Admin">*[System[Provider[@Name='Microsoft-Windows-AppModel-Runtime'] and EventID=201] and EventData[Data[@Name='ApplicationName']='OpenAI.Codex_2p2nqsd0c76g0!App' and Data[@Name='ImageName']='ChatGPT.exe']]</Select></Query></QueryList>]]></Subscription>
      <ValueQueries><Value name="HostPid">Event/EventData/Data[@Name='ProcessID']</Value></ValueQueries>
    </EventTrigger>
  </Triggers>
  <Principals>
    <Principal id="User">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="User">
    <Exec><Command>{exe}</Command><Arguments>--scheduled-host "$(HostPid)"</Arguments></Exec>
  </Actions>
</Task>
"#
    );
    Ok(xml)
}

pub fn write(path: OsString) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(definition(&sid()?, &std::env::current_exe()?)?.as_bytes())
}

pub fn integrate(enable: bool) -> io::Result<()> {
    change(enable, &std::env::current_exe()?, true)
}

pub(crate) fn change(enable: bool, executable: &Path, preview: bool) -> io::Result<()> {
    let sid = sid()?;
    let name = name(&sid, preview);
    let exe = escape(&executable.to_string_lossy());
    let query = system_command("schtasks.exe")?
        .args(["/Query", "/TN", &name, "/XML"])
        .output()?;
    if query.status.success() {
        if enable {
            return Err(io::Error::other("验证任务已经注册"));
        }
        let xml = decode(&query.stdout);
        let command = format!("<Command>{exe}</Command>");
        if !xml.contains(&command)
            || !(xml.contains("--event-pid ") || xml.contains("--scheduled-host "))
        {
            return Err(io::Error::other("任务动作不匹配当前候选 EXE"));
        }
        // The stop may report that the task is idle. Deletion still needs to succeed.
        let _ = system_command("schtasks.exe")?
            .args(["/End", "/TN", &name])
            .output();
        return finish(system_command("schtasks.exe")?.args(["/Delete", "/TN", &name, "/F"]));
    }
    if !enable {
        return Ok(());
    }
    let file = std::env::temp_dir().join(format!("{name}-{}.xml", std::process::id()));
    let mut xml = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&file)?;
    let result = (|| {
        let bytes: Vec<u8> = std::iter::once(0xfeff_u16)
            .chain(definition(&sid, executable)?.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        xml.write_all(&bytes)?;
        drop(xml);
        finish(
            system_command("schtasks.exe")?
                .args(["/Create", "/TN", &name, "/XML"])
                .arg(&file),
        )
    })();
    let _ = fs::remove_file(file);
    result
}

fn name(sid: &str, preview: bool) -> String {
    let mode = if preview { "-Preview" } else { "" };
    format!("CodexUsageOverlayNative{mode}-{sid}")
}

fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
    if bytes.contains(&0) {
        String::from_utf16_lossy(
            &bytes
                .as_chunks::<2>().0.iter()
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

pub(crate) fn run_installed(executable: &Path) -> io::Result<()> {
    let name = name(&sid()?, false);
    let output = system_command("schtasks.exe")?
        .args(["/Query", "/TN", &name, "/XML"])
        .output()?;
    let xml = decode(&output.stdout);
    let task = roxmltree::Document::parse(&xml).map_err(io::Error::other)?;
    let mut actions = task
        .descendants()
        .filter(|node| node.has_tag_name("Actions"))
        .flat_map(|node| node.children().filter(|node| node.is_element()));
    let action = actions
        .next()
        .filter(|node| node.has_tag_name("Exec"))
        .filter(|_| actions.next().is_none())
        .ok_or_else(|| io::Error::other("计划任务的执行动作不唯一"))?;
    let field = |name| {
        action
            .children()
            .find(|child| child.has_tag_name(name))
            .and_then(|child| child.text())
    };
    if !output.status.success()
        || field("Arguments") != Some("--scheduled-host \"$(HostPid)\"")
        || field("Command").and_then(|path| Path::new(path).canonicalize().ok())
            != Some(executable.canonicalize()?)
    {
        return Err(io::Error::other("计划任务动作与固定安装不匹配"));
    }
    finish(system_command("schtasks.exe")?.args(["/Run", "/TN", &name]))
}

fn finish(command: &mut Command) -> io::Result<()> {
    let output = command.stdin(std::process::Stdio::null()).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Windows Task Scheduler 返回 {}",
        output.status
    )))
}
