// Set FNRDP's default once. Preserve all other apps and the global group mode.
var count = 0;
var ok = true;
var panelsList = panels();
for (var p = 0; p < panelsList.length; ++p) {
    var widgets = panelsList[p].widgets();
    for (var i = 0; i < widgets.length; ++i) {
        var widget = widgets[i];
        if (widget.type !== 'org.kde.plasma.icontasks' && widget.type !== 'org.kde.plasma.taskmanager') continue;
        widget.currentConfigGroup = ['General'];
        var ids = widget.readConfig('groupingAppIdBlacklist', []);
        var urls = widget.readConfig('groupingLauncherUrlBlacklist', []);
        if (typeof ids === 'string') ids = ids ? ids.split(',') : [];
        if (typeof urls === 'string') urls = urls ? urls.split(',') : [];
        ids = Array.prototype.slice.call(ids);
        urls = Array.prototype.slice.call(urls);
        if (ids.indexOf('com.flufflinux.FNRDP') < 0) ids.push('com.flufflinux.FNRDP');
        if (urls.indexOf('applications:com.flufflinux.FNRDP.desktop') < 0) urls.push('applications:com.flufflinux.FNRDP.desktop');
        widget.writeConfig('groupingAppIdBlacklist', ids);
        widget.writeConfig('groupingLauncherUrlBlacklist', urls);
        ok = ok && String(widget.readConfig('groupingAppIdBlacklist')).split(',').indexOf('com.flufflinux.FNRDP') >= 0;
        ok = ok && String(widget.readConfig('groupingLauncherUrlBlacklist')).split(',').indexOf('applications:com.flufflinux.FNRDP.desktop') >= 0;
        count += 1;
    }
}
print(JSON.stringify({ok: ok, widgets: count}));
