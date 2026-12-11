//! Optional Plasma adapter. Rust owns mirror policy; the public scripting API
//! serializes/loads panel layouts. No Plasma library ABI is linked to the host.
use crate::{crypto, json::J};
use std::{
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

fn shell(method: &str, script: Option<&str>) -> Result<String, String> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args([
        "3",
        "/usr/bin/qdbus6",
        "org.kde.plasmashell",
        "/PlasmaShell",
        method,
    ]);
    if let Some(script) = script {
        command.arg(script);
    }
    let result = command.output().map_err(|e| e.to_string())?;
    if !result.status.success() || result.stdout.len() > 4 * 1024 * 1024 {
        return Err("Plasma panel scripting is not ready".into());
    }
    String::from_utf8(result.stdout).map_err(|e| e.to_string())
}
pub(super) fn evaluate(script: &str) -> Result<String, String> {
    // The shell keeps its script engine. Never retain panel wrappers in global
    // variables after a containment or output is destroyed.
    shell(
        "org.kde.PlasmaShell.evaluateScript",
        Some(&format!("(function(){{{script}}})()")),
    )
}
fn metadata(names: &[String]) -> Result<J, String> {
    let names = J::Array(names.iter().cloned().map(J::String).collect()).encode();
    let script = format!(
        r#"
        var result={{panels:[],outputs:[]}}; var p=panels();
        for(var i=0;i<p.length;i++){{
            var ids=p[i].widgetIds;
            p[i].currentConfigGroup=["General"];
            var order=p[i].readConfig("AppletOrder","").split(";").map(Number);
            if(order.length===ids.length && order.every(function(id){{return ids.indexOf(id)>=0;}})) ids=order;
            var widgets=[];
            for(var j=0;j<ids.length;j++){{
                var w=p[i].widgetById(ids[j]); var config={{}};
                w.currentConfigGroup=["General"];
                var keys=w.configKeys; var group={{}};
                // The layout exporter stores values as strings. A string
                // assigned to KConfig's live StringList becomes one launcher.
                // Read list settings with their original QVariant list type.
                var lists=[];
                if(w.type==="org.kde.plasma.icontasks" || w.type==="org.kde.plasma.taskmanager") lists=["launchers"];
                if(w.type==="org.kde.plasma.systemtray") lists=["extraItems","knownItems","hiddenItems","shownItems"];
                for(var k=0;k<lists.length;k++) if(keys.indexOf(lists[k])>=0) group[lists[k]]=w.readConfig(lists[k],[]);
                if(w.type==="org.kde.plasma.systemtray" && keys.indexOf("showAllItems")>=0) group.showAllItems=w.readConfig("showAllItems",false);
                if(Object.keys(group).length) config["/General"]=group;
                widgets.push({{plugin:w.type,config:config}});
            }}
            p[i].currentConfigGroup=["FNRDP"];
            result.panels.push({{id:p[i].id,screen:p[i].screen,
                token:p[i].readConfig("MirrorToken",""),
                output:p[i].readConfig("MirrorOutput",""),widgets:widgets}});
        }}
        var names={names};
        for(var i=0;i<names.length;i++){{
            var screen=screenForConnector(names[i]);
            result.outputs.push({{name:names[i],screen:screen}});
        }}
        print(JSON.stringify(result));
    "#
    );
    J::parse(evaluate(&script)?.as_bytes())
}
fn remove(items: &[&J]) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let mut script = String::new();
    for panel in items {
        let id = panel["id"].int();
        if id > 0 {
            script += &format!("var p=panelById({id});if(p){{p.remove();}}\n");
        }
    }
    evaluate(&script).map(|_| ())
}
fn marker() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var("FNRDP_HOST_STATE")
            .or_else(|_| std::env::var("FNRDP_HOST_RUNTIME"))
            .unwrap_or_default(),
    )
    .join("remote-panels")
}
fn cleanup(token: Option<&str>) -> bool {
    let result = (|| {
        let data = metadata(&[])?;
        let owned = data["panels"]
            .arr()
            .iter()
            .filter(|p| !p["token"].str().is_empty() && token.is_none_or(|t| p["token"].str() == t))
            .collect::<Vec<_>>();
        remove(&owned)
    })();
    match result {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Remote panel cleanup deferred: {error}");
            false
        }
    }
}
pub fn recover() {
    if marker().is_file() && cleanup(None) {
        let _ = std::fs::remove_file(marker());
    }
}
fn serialized_layout(text: &str) -> Result<J, String> {
    let prefix = text
        .find("var layout =")
        .ok_or("Unknown Plasma layout export")?;
    let text = &text[prefix + "var layout =".len()..];
    let end = text.rfind("\n;").ok_or("Incomplete Plasma layout export")?;
    J::parse(text[..end].trim().as_bytes())
}
fn strip_instance_references(value: &mut J) {
    match value {
        J::Object(map) => {
            for key in ["SystrayContainmentId", "AppletOrder", "/Shortcuts"] {
                map.remove(key);
            }
            for child in map.values_mut() {
                strip_instance_references(child);
            }
        }
        J::Array(values) => {
            for child in values {
                strip_instance_references(child);
            }
        }
        _ => {}
    }
}
fn mirror(template: &J, token: &str, output: &str, screen: i64) -> J {
    let mut panel = template.clone();
    strip_instance_references(&mut panel);
    let mut config = panel["config"].map();
    let mut root = panel["config"]["/"].map();
    root.insert("lastScreen".into(), screen.to_string().into());
    config.insert("/".into(), J::Object(root));
    config.insert(
        "/FNRDP".into(),
        J::obj([
            ("MirrorToken", token.into()),
            ("MirrorOutput", output.into()),
        ]),
    );
    if let J::Object(map) = &mut panel {
        map.insert("config".into(), J::Object(config));
    }
    panel
}
fn live_widget_config(template: &J, widgets: &[J]) -> Result<J, String> {
    let mut template = template.clone();
    let J::Object(ref mut panel) = template else {
        return Err("Invalid panel export".into());
    };
    let Some(J::Array(applets)) = panel.get_mut("applets") else {
        return Err("Missing exported panel widgets".into());
    };
    if applets.len() != widgets.len() {
        return Err("Panel widgets changed while exporting".into());
    }
    for (applet, live) in applets.iter_mut().zip(widgets) {
        if applet["plugin"] != live["plugin"] {
            return Err("Panel widget order changed while exporting".into());
        }
        let mut config = applet["config"].map();
        for (group, values) in live["config"].map() {
            let mut entries = config.get(&group).map(J::map).unwrap_or_default();
            entries.extend(values.map());
            config.insert(group, J::Object(entries));
        }
        if let J::Object(applet) = applet {
            applet.insert("config".into(), J::Object(config));
        }
    }
    Ok(template)
}
pub fn sync(names: &[String], token: &str) -> Result<(), String> {
    if names.is_empty()
        || names.len() > 8
        || token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || names
            .iter()
            .any(|n| !(n.starts_with("Virtual-FNRDP-") || n.starts_with("FNRDP-")))
    {
        return Err("Invalid owned remote panels request".into());
    }
    let mut data = metadata(names)?;
    if data["outputs"].arr().iter().any(|o| o["screen"].int() < 0) {
        return Err("Plasma has not registered the remote screens".into());
    }
    let stale = data["panels"]
        .arr()
        .iter()
        .filter(|p| {
            !p["token"].str().is_empty()
                && (p["token"].str() != token || !names.iter().any(|n| n == p["output"].str()))
        })
        .collect::<Vec<_>>();
    let removed = !stale.is_empty();
    remove(&stale)?;
    if removed {
        data = metadata(names)?;
    }
    let primary = data["outputs"].arr()[0]["screen"].int();
    let panels = data["panels"].arr();
    let source = panels
        .iter()
        .position(|p| p["token"].str().is_empty() && p["screen"].int() == primary)
        .or_else(|| panels.iter().position(|p| p["token"].str().is_empty()))
        .ok_or("No main panel is available to mirror")?;
    let layout = serialized_layout(&shell("org.kde.PlasmaShell.dumpCurrentLayoutJS", None)?)?;
    if layout["panels"].arr().len() != panels.len() {
        return Err("Panel list changed while exporting".into());
    }
    let template = layout["panels"]
        .arr()
        .get(source)
        .ok_or("Panel export changed during configuration")?;
    let template = live_widget_config(template, panels[source]["widgets"].arr())?;
    // The serialized importer rounds fractional grid-unit heights and may use
    // its 72px default on a new screen. Restore the real logical thickness
    // after assigning the output, preserving compact panels across mixed DPI.
    // Panel.height dereferences its live PanelView in Plasma 6.8. A panel
    // retained for a removed screen has no view, so never query its geometry.
    let thickness = if panels[source]["screen"].int() == primary {
        evaluate(&format!(
            "print(panelById({}).height);",
            panels[source]["id"].int()
        ))?
        .trim()
        .parse::<i64>()
        .unwrap_or(44)
        .clamp(16, 256)
    } else {
        44
    };
    let mut clones = Vec::new();
    for target in data["outputs"].arr() {
        if target["screen"].int() == primary {
            continue;
        }
        // Preserve the user's own panels, and never duplicate our live mirrors.
        if panels.iter().any(|p| {
            (p["token"].str().is_empty() && p["screen"].int() == target["screen"].int())
                || (p["token"].str() == token && p["output"].str() == target["name"].str())
        }) {
            continue;
        }
        clones.push(mirror(
            &template,
            token,
            target["name"].str(),
            target["screen"].int(),
        ));
    }
    if !clones.is_empty() {
        let payload = J::obj([
            ("serializationFormatVersion", "1".into()),
            ("desktops", J::Array(vec![])),
            ("panels", J::Array(clones)),
        ]);
        evaluate(&format!(
            "getApiVersion(1).loadSerializedLayout({});",
            payload.encode()
        ))?;
    }
    let after = metadata(names)?;
    let mut script = String::new();
    for panel in after["panels"]
        .arr()
        .iter()
        .filter(|p| p["token"].str() == token)
    {
        if let Some(target) = after["outputs"]
            .arr()
            .iter()
            .find(|o| o["name"] == panel["output"])
        {
            script += &format!(
                "var p=panelById({});p.screen={};p.height={thickness};\n",
                panel["id"].int(),
                target["screen"].int()
            );
        }
    }
    if !script.is_empty() {
        evaluate(&script)?;
    }
    // Old desktop models are released asynchronously while panels settle.
    // Refresh once here, inside the bounded transition helper, never at idle.
    std::thread::sleep(Duration::from_millis(300));
    super::plasma::restore_remote_positions(names)?;
    Ok(())
}
pub struct Mirrors {
    token: String,
    names: Vec<String>,
    child: Option<Child>,
    due: Instant,
    attempts: u8,
}
impl Mirrors {
    pub fn new() -> Self {
        Self {
            token: crypto::random::<16>()
                .map(|v| crypto::hex(&v))
                .unwrap_or_default(),
            names: vec![],
            child: None,
            due: Instant::now(),
            attempts: 0,
        }
    }
    pub fn configure(&mut self, names: Vec<String>) {
        if self.token.len() != 32 || names.is_empty() {
            return;
        }
        if std::fs::write(marker(), b"pending\n").is_err() {
            return;
        }
        self.stop();
        self.names = names;
        self.attempts = 5;
        self.due = Instant::now() + Duration::from_secs(1);
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Cancel pending D-Bus commands too, so a late helper cannot add a
            // panel after this session has already removed its owned mirrors.
            unsafe {
                kill(-(child.id() as i32), 15);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    pub fn poll(&mut self) {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    if status.success() {
                        self.attempts = 0;
                    }
                    self.due = Instant::now() + Duration::from_secs(1);
                }
                Ok(None) => return,
                Err(_) => {
                    self.stop();
                }
            }
        }
        if self.attempts == 0 || Instant::now() < self.due {
            return;
        }
        self.attempts -= 1;
        let names = J::Array(self.names.iter().cloned().map(J::String).collect()).encode();
        self.child = Command::new("/usr/bin/fnrdp-host")
            .args(["--sync-panels", &self.token, &names])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .ok();
    }
    pub fn finish(&mut self) {
        self.stop();
        if !self.names.is_empty() && cleanup(Some(&self.token)) {
            let _ = std::fs::remove_file(marker());
        }
        self.names.clear();
    }
}
impl Drop for Mirrors {
    fn drop(&mut self) {
        self.finish();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_launcher_lists_keep_commas_inside_paths_and_tray_preferences() {
        let exported = J::parse(br#"{"applets":[{"plugin":"org.kde.plasma.icontasks","config":{"/General":{"launchers":"apps:a,file:///a,b","groupingStrategy":"1"}}},{"plugin":"org.kde.plasma.systemtray","config":{}}]}"#).unwrap();
        let live = J::parse(br#"[{"plugin":"org.kde.plasma.icontasks","config":{"/General":{"launchers":["apps:a","file:///a,b"]}}},{"plugin":"org.kde.plasma.systemtray","config":{"/General":{"shownItems":["org.kde.plasma.volume"],"showAllItems":true}}}]"#).unwrap();
        let fixed = live_widget_config(&exported, live.arr()).unwrap();
        assert_eq!(
            fixed["applets"].arr()[0]["config"]["/General"]["launchers"]
                .arr()
                .len(),
            2
        );
        assert_eq!(
            fixed["applets"].arr()[0]["config"]["/General"]["launchers"].arr()[1].str(),
            "file:///a,b"
        );
        assert_eq!(
            fixed["applets"].arr()[0]["config"]["/General"]["groupingStrategy"].str(),
            "1"
        );
        assert!(fixed["applets"].arr()[1]["config"]["/General"]["showAllItems"].bool());
        assert!(live_widget_config(&exported, &[]).is_err());
        let mut changed = live.arr().to_vec();
        changed.swap(0, 1);
        assert!(live_widget_config(&exported, &changed).is_err());
    }
    #[test]
    fn cloning_keeps_vertical_layout_and_settings_without_reusing_applet_ids() {
        let template=J::parse(br#"{"location":"left","height":3,"config":{"/":{"lastScreen":"0","AppletOrder":"3;4"}},"applets":[{"plugin":"org.kde.plasma.systemtray","config":{"/General":{"SystrayContainmentId":"9","showAllItems":true}}}]}"#).unwrap();
        let clone = mirror(&template, "abc", "Virtual-FNRDP-test", 2);
        assert_eq!(clone["location"].str(), "left");
        assert_eq!(clone["config"]["/"]["lastScreen"].str(), "2");
        assert!(!clone["config"]["/"].has("AppletOrder"));
        assert!(!clone["applets"].arr()[0]["config"]["/General"].has("SystrayContainmentId"));
        assert!(clone["applets"].arr()[0]["config"]["/General"]["showAllItems"].bool());
        assert_eq!(template["config"]["/"]["lastScreen"].str(), "0");
    }
}
