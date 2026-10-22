//! Bound Plasma's cold-start handoff to real desktop/output registration.
//! Never reset the user's icon map or replace an existing selected activity.
use crate::json::J;
use std::{
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn valid_activity(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn snapshot(names: &[String]) -> Result<J, String> {
    let names = J::Array(names.iter().cloned().map(J::String).collect()).encode();
    let script = format!(
        r#"
        var d=desktops(), result={{activity:currentActivity(),desktops:[],outputs:[]}};
        for(var i=0;i<d.length;i++){{
            d[i].currentConfigGroup=[];
            result.desktops.push({{id:d[i].id,screen:d[i].screen,activity:d[i].readConfig("activityId","")}});
        }}
        var names={names};
        for(var i=0;i<names.length;i++) result.outputs.push({{name:names[i],screen:screenForConnector(names[i])}});
        print(JSON.stringify(result));
    "#
    );
    J::parse(super::panels::evaluate(&script)?.as_bytes())
}
// FolderView captures the current activity when its model is constructed.
// Repair only a stale saved selection, before Plasma constructs those models.
// Changing it afterwards can give screens different icon-mapping namespaces.
fn saved_activity_replacement(activities: &J, state: &J, desktop: &J) -> Option<String> {
    let known: Vec<_> = activities
        .map()
        .keys()
        .filter_map(|key| key.strip_prefix("activities/"))
        .filter(|id| valid_activity(id))
        .map(str::to_owned)
        .collect();
    let current = state["main/currentActivity"].str();
    if current.is_empty() || known.iter().any(|id| id == current) {
        return None;
    }
    let config = desktop.map();
    let mut primary = Vec::new();
    for (key, value) in &config {
        let Some(group) = key.strip_suffix("/activityId") else {
            continue;
        };
        if !group.starts_with("Containments][") || group.matches("][").count() != 1 {
            continue;
        }
        let plugin = desktop[&format!("{group}/plugin")].str();
        if matches!(
            plugin,
            "org.kde.plasma.folder" | "org.kde.desktopcontainment"
        ) && config.contains_key(&format!("{group}/lastScreen"))
            && desktop[&format!("{group}/lastScreen")].int() == 0
            && known.iter().any(|id| id == value.str())
            && !primary.iter().any(|id| id == value.str())
        {
            primary.push(value.str().to_owned());
        }
    }
    if primary.len() == 1 {
        primary.pop()
    } else if primary.is_empty() && known.len() == 1 {
        known.into_iter().next()
    } else {
        None
    }
}
fn read_config(path: &std::path::Path) -> Result<J, String> {
    crate::settings::decode(
        &String::from_utf8(crate::storage::read(path, 4 * 1024 * 1024)?)
            .map_err(|e| e.to_string())?,
    )
}
pub(super) fn prepare_activity() -> Result<(), String> {
    let config = crate::settings::xdg("XDG_CONFIG_HOME", ".config");
    let state =
        crate::settings::xdg("XDG_STATE_HOME", ".local/state").join("kactivitymanagerdstaterc");
    if !state.is_file() || !config.join("kactivitymanagerdrc").is_file() {
        return Ok(());
    }
    let activities = read_config(&config.join("kactivitymanagerdrc"))?;
    let saved = read_config(&state)?;
    let desktop =
        read_config(&config.join("plasma-org.kde.plasma.desktop-appletsrc")).unwrap_or(J::Null);
    if let Some(id) = saved_activity_replacement(&activities, &saved, &desktop) {
        let status = Command::new("/usr/bin/kwriteconfig6")
            .arg("--file")
            .arg(&state)
            .args(["--group", "main", "--key", "currentActivity", &id])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Could not repair the saved Plasma activity".into());
        }
        eprintln!("Repaired stale Plasma activity selection before desktop startup");
    }
    Ok(())
}
fn registered(state: &J, names: &[String]) -> bool {
    let current = state["activity"].str();
    if !valid_activity(current) {
        return false;
    }
    let desktops = state["desktops"].arr();
    !desktops.is_empty()
        && names.iter().all(|name| {
            state["outputs"].arr().iter().any(|o| {
                o["name"].str() == name
                    && o["screen"].int() >= 0
                    && desktops
                        .iter()
                        .any(|d| d["screen"] == o["screen"] && d["activity"].str() == current)
            })
        })
}
pub(super) fn wait_for(names: &[String]) -> Result<(), String> {
    let start = Instant::now();
    let mut previous = None;
    loop {
        if let Ok(state) = snapshot(names) {
            if registered(&state, names) {
                // Confirm on another event-loop turn: the bus name can exist
                // before shell/FolderView startup and screen registration end.
                if previous.as_ref() == Some(&state) {
                    return Ok(());
                }
                previous = Some(state);
            } else {
                previous = None;
            }
        }
        if start.elapsed() >= Duration::from_secs(8) {
            return Err("Plasma is still preparing the desktop and monitor layout".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub(super) fn refresh_folders(names: &[String]) -> Result<(), String> {
    let names = J::Array(names.iter().cloned().map(J::String).collect()).encode();
    // Plasma 6.8 can destroy an old FolderModel after its replacement has
    // registered the same screen. Re-register after the output/panel handoff,
    // using the public configuration API, without replacing the containment.
    // Both URL writes run in one shell invocation; no alternate folder is
    // rendered and the original preference is restored immediately.
    super::panels::evaluate(&format!(r##"
        var names={names}, screens=names.map(function(n){{return screenForConnector(n);}});
        var d=desktops(), activity=currentActivity();
        d.sort(function(a,b){{return a.screen-b.screen;}});
        for(var i=0;i<d.length;i++){{
            if(d[i].type!=="org.kde.plasma.folder" || d[i].screen<0 || screens.indexOf(d[i].screen)<0) continue;
            d[i].currentConfigGroup=[];
            if(d[i].readConfig("activityId","")!==activity) continue;
            d[i].currentConfigGroup=["General"];
            var url=d[i].readConfig("url","desktop:/");
            if(!url) continue;
            // FolderModel URL resets also reset Positioner's in-memory map.
            // Suspend manual positioning during re-registration and preserve
            // its serialized data until the original listing resumes.
            var order=d[i].readConfig("sortMode",-1), keep={{}}, keys=d[i].configKeys;
            ["positions","changedPositions","lastResolution"].forEach(function(k){{
                if(keys.indexOf(k)>=0) keep[k]=d[i].readConfig(k,"");
            }});
            if(order===-1) d[i].writeConfig("sortMode",0);
            d[i].writeConfig("url",url.split("#")[0]+"#fnrdp-screen-registration");
            d[i].writeConfig("url",url);
            Object.keys(keep).forEach(function(k){{d[i].writeConfig(k,keep[k]);}});
            if(order===-1) d[i].writeConfig("sortMode",order);
        }}
    "##)).map(|_| ())
}

pub(super) fn capture_positions() -> Result<J, String> {
    J::parse(
        super::panels::evaluate(
            r#"
        var d=desktops(), result=[];
        for(var i=0;i<d.length;i++){
            if(d[i].type!=="org.kde.plasma.folder") continue;
            d[i].currentConfigGroup=[];
            var activity=d[i].readConfig("activityId","");
            d[i].currentConfigGroup=["General"];
            var config={}, keys=d[i].configKeys;
            ["positions","changedPositions","lastResolution","sortMode"].forEach(function(k){
                if(keys.indexOf(k)>=0) config[k]=d[i].readConfig(k,"");
            });
            result.push({id:d[i].id,activity:activity,config:config});
        }
        print(JSON.stringify(result));
    "#,
        )?
        .as_bytes(),
    )
}

fn position_document(value: &J) -> Option<J> {
    let text = value.str().replace("\\,", ",");
    J::parse(text.as_bytes())
        .ok()
        .filter(|j| matches!(j, J::Object(_)))
}
fn merge_positions(native: &J, remote: &J) -> J {
    let mut result = std::collections::BTreeMap::new();
    if let Some(native_positions) = position_document(&native["positions"]) {
        let mut positions = position_document(&remote["positions"])
            .unwrap_or(J::Null)
            .map();
        positions.extend(native_positions.map());
        result.insert("positions".into(), J::Object(positions).encode().into());
        // Remote moves must not be propagated back into a saved native
        // resolution. New files remain on disk and get free native grid slots.
        result.insert(
            "changedPositions".into(),
            native["changedPositions"].str().into(),
        );
    }
    for key in ["lastResolution", "sortMode"] {
        if native.map().contains_key(key) {
            result.insert(key.into(), native[key].clone());
        }
    }
    J::Object(result)
}
pub(super) fn restore_remote_positions(names: &[String]) -> Result<(), String> {
    let path = super::layout::remote_icon_path();
    if !path.is_file() {
        return refresh_folders(names);
    }
    match crate::storage::read(&path, 4 * 1024 * 1024).and_then(|bytes| J::parse(&bytes)) {
        Ok(saved) if !saved.arr().is_empty() => restore_positions(&saved, names),
        _ => refresh_folders(names),
    }
}
pub(super) fn restore_positions(saved: &J, names: &[String]) -> Result<(), String> {
    if saved.arr().is_empty() {
        return Ok(());
    }
    let current = capture_positions()?;
    let mut script = String::new();
    for old in saved.arr() {
        let Some(now) = current
            .arr()
            .iter()
            .find(|d| d["id"] == old["id"] && d["activity"] == old["activity"])
        else {
            continue;
        };
        let config = merge_positions(&old["config"], &now["config"]);
        if config.map().is_empty() {
            continue;
        }
        script += &format!(
            r#"
            var all=desktops(), target=null;
            for(var i=0;i<all.length;i++) if(all[i].id==={}) target=all[i];
            if(target){{ target.currentConfigGroup=["General"]; var c={};
                Object.keys(c).forEach(function(k){{target.writeConfig(k,c[k]);}});
            }}
        "#,
            old["id"].int(),
            config.encode()
        );
    }
    if !script.is_empty() {
        super::panels::evaluate(&script)?;
    }
    refresh_folders(names)
}

pub(super) fn recover_positions(path: &std::path::Path) -> Result<(), String> {
    if super::auth::uid() < 1000 {
        return Err("A desktop account is required".into());
    }
    let bytes = crate::storage::read(path, 4 * 1024 * 1024)?;
    let pending = J::parse(&bytes)?;
    let names = pending["outputs"]
        .arr()
        .iter()
        .map(|n| n.str().to_owned())
        .collect::<Vec<_>>();
    if names.is_empty()
        || names
            .iter()
            .any(|n| n.starts_with("FNRDP-") || n.starts_with("Virtual-FNRDP-"))
    {
        return Err("Native desktop outputs are required".into());
    }
    wait_for(&names)?;
    thread::sleep(Duration::from_millis(300));
    let outputs = super::layout::outputs()?;
    if !super::session::owns_physical_console(super::auth::uid())
        || outputs["outputs"].arr().iter().any(|o| {
            o["enabled"].bool()
                && (o["name"].str().starts_with("FNRDP-")
                    || o["name"].str().starts_with("Virtual-FNRDP-"))
        })
    {
        return Err("Desktop icon restoration deferred during remote ownership".into());
    }
    restore_positions(&pending["desktops"], &names)?;
    if crate::storage::read(path, 4 * 1024 * 1024).is_ok_and(|now| now == bytes) {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: &str = "11111111-1111-1111-1111-111111111111";
    const SECOND: &str = "22222222-2222-2222-2222-222222222222";
    #[test]
    fn native_positions_win_without_discarding_remote_resolution_or_files() {
        let native = J::obj([
            (
                "positions",
                r#"{"1280x800":["8","6","native.txt","2","3"]}"#.into(),
            ),
            ("changedPositions", "{}".into()),
        ]);
        let remote=J::obj([
            ("positions", r#"{"1280x800":["8","6","native.txt","0","0"],"2560x1440":["20","12","new.txt","1","1"]}"#.into()),
            ("changedPositions", r#"{"native.txt":["0","0","2560x1440"]}"#.into()),
        ]);
        let merged = merge_positions(&native, &remote);
        let positions = J::parse(merged["positions"].str().as_bytes()).unwrap();
        assert_eq!(positions["1280x800"].arr()[3].str(), "2");
        assert_eq!(positions["2560x1440"].arr()[2].str(), "new.txt");
        assert_eq!(merged["changedPositions"].str(), "{}");
        assert!(merge_positions(&J::Null, &remote).map().is_empty());
        assert!(
            merge_positions(&J::obj([("positions", "invalid".into())]), &remote)
                .map()
                .is_empty()
        );
    }
    fn state(activity: &str) -> J {
        J::obj([
            ("activity", activity.into()),
            (
                "desktops",
                J::Array(vec![J::obj([
                    ("screen", 0.into()),
                    ("activity", SECOND.into()),
                ])]),
            ),
            (
                "outputs",
                J::Array(vec![J::obj([
                    ("name", "Virtual-FNRDP-test".into()),
                    ("screen", 0.into()),
                ])]),
            ),
        ])
    }
    #[test]
    fn repair_saved_selection_before_folder_models_exist() {
        let activities =
            crate::settings::decode(&format!("[activities]\n{FIRST}=First\n{SECOND}=Second\n"))
                .unwrap();
        let invalid = crate::settings::decode("[main]\ncurrentActivity=removed\n").unwrap();
        let desktop = crate::settings::decode(&format!(
            "[Containments][27]\nactivityId={SECOND}\nlastScreen=0\nplugin=org.kde.plasma.folder\n"
        ))
        .unwrap();
        assert_eq!(
            saved_activity_replacement(&activities, &invalid, &desktop),
            Some(SECOND.into())
        );
        let valid = crate::settings::decode(&format!("[main]\ncurrentActivity={FIRST}\n")).unwrap();
        assert_eq!(
            saved_activity_replacement(&activities, &valid, &desktop),
            None
        );
        assert_eq!(
            saved_activity_replacement(&activities, &J::Null, &desktop),
            None
        );
        assert_eq!(
            saved_activity_replacement(&activities, &invalid, &J::Null),
            None
        );
        let single = crate::settings::decode(&format!("[activities]\n{FIRST}=Default\n")).unwrap();
        assert_eq!(
            saved_activity_replacement(&single, &invalid, &J::Null),
            Some(FIRST.into())
        );
        let ambiguous = crate::settings::decode(&format!("[Containments][1]\nactivityId={FIRST}\nlastScreen=0\nplugin=org.kde.plasma.folder\n[Containments][2]\nactivityId={SECOND}\nlastScreen=0\nplugin=org.kde.plasma.folder\n")).unwrap();
        assert_eq!(
            saved_activity_replacement(&activities, &invalid, &ambiguous),
            None
        );
        assert!(!valid_activity("../activity"));
    }
    #[test]
    fn wait_until_current_activity_and_all_output_desktops_are_registered() {
        let names = vec!["Virtual-FNRDP-test".into()];
        assert!(!registered(&state(""), &names));
        assert!(!registered(&state(FIRST), &names));
        assert!(registered(&state(SECOND), &names));
        assert!(!registered(&state(SECOND), &["Virtual-FNRDP-late".into()]));
    }
}
