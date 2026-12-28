// Opt-in UI and live integration scenarios. C++ supplies only generic Qt operations.
import QtQuick
import QtQuick.Window
import QtQuick.Controls

Item {
    id: check
    visible: false
    required property var window
    required property var displays
    property var launch
    property bool liveStarted: false
    property bool finished: false
    property bool credentialRequested: false
    property bool forgettingPassword: false
    property var fileFixture
    property bool copiedIncoming: false
    property var visibilityHistory: []
    Connections {
        target: check.window
        function onVisibilityChanged() {
            if (check.launch && check.has("--ui-agent"))
                check.visibilityHistory.push({visibility: check.window.visibility, time: Date.now(),
                    managerFullscreen: check.displays.fullscreen, updating: check.displays.updating})
        }
    }
    function has(flag) {
        return launch.args.indexOf(flag) >= 0;
    }
    function arg(flag, offset) {
        const i = launch.args.indexOf(flag);
        return i >= 0 ? launch.args[i + (offset || 1)] || "" : "";
    }
    function find(name) {
        const item = qtBridge.find(window, name);
        require(item !== null, "Missing UI object: " + name);
        return item;
    }
    function require(value, message) {
        if (!value)
            throw new Error(message);
    }
    function guard(fn) {
        if (finished)
            return;
        try {
            fn();
        } catch (e) {
            console.error(e.message);
            if (launch && has("--check-localization"))
                qtBridge.io({ op: "write", path: arg("--capture-ui") + "/failure.txt", text: e.message });
            if (launch && has("--check-credentials-resize"))
                qtBridge.io({ op: "write", path: arg("--check-credentials-resize") + "/failure.txt", text: e.message });
            if (launch && has("--check-error-dialogs"))
                qtBridge.io({ op: "write", path: arg("--check-error-dialogs") + "/failure.txt", text: e.message });
            if (launch && has("--check-info-pin"))
                qtBridge.io({ op: "write", path: arg("--check-info-pin") + "/failure.txt", text: e.message });
            done(9);
        }
    }
    function done(code) {
        if (finished)
            return;
        finished = true;
        rdp.disconnectFromHost();
        qtBridge.finish(code || 0);
    }
    function after(ms, fn) {
        const timer = timerComponent.createObject(check, {
            interval: ms,
            action: fn
        });
        timer.start();
    }
    function until(condition, fn, count) {
        count = count === undefined ? 150 : count;
        after(100, function () {
            if (condition())
                fn();
            else {
                require(count > 0, "Timed out waiting for UI/server state");
                until(condition, fn, count - 1);
            }
        });
    }
    function capture(target, path, completed) {
        if (target.popupType !== undefined && target.contentItem) {
            require(target.contentItem.parent.grabToImage(function (result) {
                check.guard(function () {
                    require(result.saveToFile(path), "Screenshot failed: " + path);
                    if (completed) completed();
                });
            }), "Popup capture failed: " + path);
            return;
        }
        require(qtBridge.capture(target, path), "Screenshot failed: " + path);
        if (completed) completed();
    }
    function click(name, parent, animate) {
        const item = parent ? qtBridge.find(parent.contentItem || parent, name) : find(name);
        require(item !== null, "Missing UI object: " + name);
        require(item.visible && item.enabled, "Control unavailable: " + name);
        if (animate) item.animateClick();
        else qtBridge.click(item);
    }
    function io(request) {
        const result = qtBridge.io(request);
        require(!result.error, result.error || "Integration operation failed");
        return result.value;
    }
    function key(qt, scan, modifiers) {
        const surface = find("remoteSurface");
        qtBridge.key(surface, qt, scan, true, modifiers || 0);
        qtBridge.key(surface, qt, scan, false, modifiers || 0);
    }
    function combo(modifier, modScan, qt, scan, flags) {
        const surface = find("remoteSurface");
        qtBridge.key(surface, modifier, modScan, true, 0);
        key(qt, scan, flags);
        qtBridge.key(surface, modifier, modScan, false, 0);
    }
    function command(text) {
        combo(Qt.Key_Meta, 133, Qt.Key_R, 27, Qt.MetaModifier);
        after(1000, function () {
            combo(Qt.Key_Control, 37, Qt.Key_A, 38, Qt.ControlModifier);
            rdp.pasteText(text);
            after(600, function () {
                key(Qt.Key_Return, 36);
            });
        });
    }
    Component {
        id: timerComponent
        Timer {
            property var action
            onTriggered: {
                check.guard(action);
                destroy();
            }
        }
    }
    Component.onCompleted: {
        launch = qtBridge.takeBoot();
        after(350, start);
    }
    function start() {
        if (has("--ui-agent"))
            startAgent();
        if (has("--screenshot"))
            after(1500, function () {
                capture(window, arg("--screenshot"));
            });
        if (launch.smoke) {
            rdp.setOption("computer", launch.host);
            rdp.setOption("username", launch.user);
            if (has("--share-folder"))
                rdp.setOption("shareFolder", arg("--share-folder"));
            if (!has("--keep-open"))
                after((has("--exercise-files") || has("--exercise-files-large")) ? 190000 : 120000, function () {
                    done(4);
                });
            until(function () {
                return !passwords.busy;
            }, function () {
                if (has("--forget-password")) {
                    forgettingPassword = true;
                    passwords.forget();
                } else if (has("--use-saved-password") || has("--through-credentials"))
                    window.requestConnection();
                else {
                    const secret = launch.secret;
                    launch.secret = "";
                    rdp.connectToHost(secret, has("--save-password"), false);
                }
            });
        } else if (has("--capture-ui"))
            captureUi();
        else if (has("--capture-about"))
            captureAbout();
        else if (has("--check-credentials-resize"))
            checkCredentialsResize();
        else if (has("--capture-credentials"))
            captureCredentials();
        else if (has("--check-connection-bar"))
            checkBar();
        else if (has("--check-multi-monitor"))
            checkMulti();
        else if (has("--check-display-projection"))
            checkStableProjection();
        else if (has("--check-bar-dialog-monitors"))
            checkBarDialogMonitors();
        else if (has("--check-scrolling"))
            checkScrolling();
        else if (has("--check-saved-login"))
            checkSavedLogin();
        else if (has("--check-connection-controls"))
            checkControls();
        else if (has("--check-launcher-enter"))
            checkLauncherEnter();
        else if (has("--check-launcher-return"))
            checkLauncherReturn();
        else if (has("--check-error-dialogs"))
            checkErrorDialogs();
        else if (has("--check-info-pin"))
            checkInformationPin();
        else if (has("--check-loading-animation"))
            checkLoadingAnimation();
        else if (has("--check-playback-popup"))
            checkPlaybackPopup();
        else if (has("--check-history"))
            checkHistory();
        else if (has("--check-escape-connect")) {
            rdp.setOption("computer", arg("--check-escape-connect"));
            rdp.setOption("username", "escape-fixture");
            rdp.setOption("reconnect", "1");
            rdp.connectToHost("", false, false);
            until(function () { return find("connectionProgressDialog").opened && window.active; }, function () {
                require(window.busy, "No connection in progress");
                qtBridge.key(window.contentItem, Qt.Key_Escape, 9, true, 0, true);
                qtBridge.key(window.contentItem, Qt.Key_Escape, 9, false, 0, true);
                until(function () { return rdp.state === "disconnected" || rdp.state === "idle"; }, function () {
                    require(!window.connectionProgressVisible, "Escape left the connection pending");
                    done(0);
                }, 25);
            });
        } else if (has("--check-preflight")) {
            rdp.setOption("computer", arg("--check-preflight"));
            window.requestConnection();
            until(function () {
                return rdp.state === "error" || credentialRequested;
            }, function () {
                require(credentialRequested === has("--expect-credentials"), "Accessibility check prompted incorrectly");
                require(find("credentialsDialog").visible === credentialRequested, "Credential visibility mismatch");
                capture(credentialRequested ? find("credentialsDialog") : window, arg("--check-preflight", 2));
                done(0);
            });
        } else if (launch.args.length === 2 && launch.args[0] === "--recent") {
            // Rust resolves only known launcher IDs and clears stale targets.
            if (rdp.config.computer.trim().length > 0) {
                window.launchConnectionPending = true;
                window.startLaunchedConnection();
            }
        } else if (launch.profile) {
            const profile = launch.profile.startsWith("file:") ? launch.profile : "file:" + launch.profile;
            if (has("--import-only"))
                rdp.openProfile(profile);
            else
                window.openConnectionFile(profile);
            if (has("--check-profile-launch"))
                until(function () {
                    return has("--import-only") || credentialRequested || rdp.state === "error";
                }, function () {
                    require(has("--import-only") ? !credentialRequested && rdp.state === "idle" : has("--expect-profile-error") ? !credentialRequested : credentialRequested, "Profile launch behavior differs");
                    capture(credentialRequested ? find("credentialsDialog") : window, arg("--check-profile-launch", 2));
                    done(0);
                });
        }
    }
    Connections {
        target: passwords
        function onPasswordReady(password, saved) {
            check.guard(function () {
                check.credentialRequested = true;
                if (!check.launch.smoke)
                    return;
                if (saved) {
                    if (rdp.state !== "connecting" && rdp.state !== "connected")
                        rdp.connectToHost(password, false, true);
                    return;
                }
                const secret = check.liveStarted ? check.launch.reconnectSecret : check.launch.secret;
                if (!secret)
                    return;
                check.after(650, function () {
                    const dialog = check.find("credentialsDialog"), field = check.find("passwordField"), save = check.find("savePasswordCheck");
                    check.require(dialog.opened && !save.checked, "Credential prompt/default Save Password invalid");
                    field.text = secret;
                    save.checked = check.has("--save-password");
                    if (check.liveStarted)
                        check.launch.reconnectSecret = "";
                    else
                        check.launch.secret = "";
                    dialog.accept();
                });
            });
        }
        function onMasterPasswordRequested(create) {
            if (!check.launch)
                return;
            check.after(500, function () {
                if (check.has("--cancel-master-password") && !check.has("--master-password-stdin")) {
                    passwords.cancelMasterPassword();
                    return;
                }
                if (check.has("--master-password-stdin")) {
                    passwords.submitMasterPassword(check.launch.master);
                    check.launch.master = "";
                    if (check.has("--cancel-master-password"))
                        check.after(10, function () {
                            passwords.cancelMasterPassword();
                        });
                }
            });
        }
        function onOperationFinished(success) {
            if (check.forgettingPassword)
                check.done(success && !passwords.stored ? 0 : 7);
        }
    }
    Connections {
        target: rdp
        function onCertificatePrompt() {
            if (check.launch && check.has("--ui-agent"))
                check.after(400, function () {
                    if (check.find("certificateDialog").opened)
                        check.require(!check.find("connectionProgressDialog").visible,
                            "The modal waiting dialog blocks certificate input");
                });
            // A kept-open test app must still ask before later manual connections.
            if (check.launch && check.launch.smoke && !check.liveStarted)
                rdp.answerCertificate(check.has("--require-trusted") || check.has("--reject-changed") ? 0 : check.has("--trust-certificate") ? 1 : 2);
        }
        function onStateChanged() {
            if (!check.launch || !check.launch.smoke)
                return;
            check.guard(function () {
                console.log(rdp.state + ": " + rdp.message);
                if (rdp.state === "connected" && !check.liveStarted) {
                    check.liveStarted = true;
                    check.after(3000, check.live);
                }
                if (rdp.state === "error") {
                    if (rdp.credentialsRejected)
                        check.after(1000, function () {
                            const dialog = check.find("credentialsDialog"), field = check.find("passwordField"), save = check.find("savePasswordCheck");
                            check.require(dialog.opened && field.text === "" && !save.checked, "Failed password was retained");
                            if (check.has("--use-saved-password"))
                                check.require(!passwords.stored, "Rejected saved password retained");
                            check.capture(dialog, check.launch.output + ".rejected.png");
                            if (!check.launch.retry) {
                                check.done(3);
                                return;
                            }
                            field.text = check.launch.retry;
                            check.launch.retry = "";
                            save.checked = check.has("--save-password");
                            dialog.accept();
                        });
                    else
                        check.done(check.has("--reject-changed") && rdp.certificate.changed ? 0 : 3);
                }
            });
        }
    }
    function captureUi() {
        const folder = arg("--capture-ui");
        io({
            op: "mkdir",
            path: folder
        });
        window.optionsExpanded = true;
        window.applyWindowLimits();
        window.width = window.expandedWidth;
        window.height = window.expandedHeight;
        const tabs = find("settingsTabs");
        const localizationResults = [];
        function audit(item, parentVisible, path) {
            const visible = parentVisible && item.visible !== false && item.opacity !== 0;
            if (!visible) return;
            const name = path + "/" + (item.objectName || String(item).split("(")[0]);
            const wrappedReadOnly = item.readOnly === true && item.wrapMode !== undefined && item.wrapMode > 0;
            if (item.text !== undefined && ((item.cursorPosition === undefined && item.truncated !== undefined) || wrappedReadOnly) && item.text.length) {
                const point = item.mapToItem(window.contentItem, 0, 0);
                const overflow = item.truncated || item.contentWidth > item.width + 2 || item.contentHeight > item.height + 2
                    || point.x < -2 || point.x + item.width > window.width + 2;
                localizationResults.push({path:name, text:item.text, width:item.width, height:item.height,
                    x:point.x, contentWidth:item.contentWidth, contentHeight:item.contentHeight, overflow:overflow});
            }
            const children = item.children || [];
            for (let index = 0; index < children.length; ++index) audit(children[index], visible, name);
        }
        function page(i) {
            tabs.currentIndex = i;
            after(300, function () {
                const view = find("settingsPages").children[i], bar = qtBridge.find(view, "settingsVerticalScrollBar");
                require(bar.visible === (view.contentItem.contentHeight > view.contentItem.height + 1), "Scrollbar visibility does not match the current page's overflow");
                if (has("--check-localization")) audit(window.contentItem, true, "page-" + i);
                capture(window, folder + "/" + ["general", "display", "local-resources", "experience", "advanced"][i] + ".png");
                if (i < tabs.count - 1)
                    page(i + 1);
                else {
                    window.optionsExpanded = false;
                    window.applyWindowLimits();
                    window.width = window.compactWidth;
                    window.height = window.compactHeight;
                    after(300, function () {
                        capture(window, folder + "/compact.png");
                        if (has("--check-localization")) {
                            audit(window.contentItem, true, "compact");
                            io({op:"write", path:folder + "/text-layout.json", text:JSON.stringify(localizationResults, null, 2)});
                            io({op:"write", path:folder + "/locale-layout.json", text:JSON.stringify({rightToLeft:window.rightToLeft, heading:find("connectionHeading").text})});
                            const overflow = localizationResults.filter(function(item) { return item.overflow; });
                            require(overflow.length === 0, "Localized text overflows: " + JSON.stringify(overflow));
                        }
                        if (has("--check-long-path")) {
                            window.optionsExpanded = true;
                            window.applyWindowLimits();
                            window.width = window.expandedWidth;
                            window.height = window.expandedHeight;
                            tabs.currentIndex = 2;
                            rdp.setOption("shareFolder", "/home/mai/" + "very-long-folder-name-without-spaces/".repeat(8));
                            after(400, function() {
                                localizationResults.length = 0;
                                audit(window.contentItem, true, "long-path");
                                io({op:"write", path:folder + "/long-path-layout.json", text:JSON.stringify(localizationResults, null, 2)});
                                require(localizationResults.filter(function(item) { return item.overflow; }).length === 0, "Long folder path overflows");
                                capture(window, folder + "/long-path.png");
                                done(0);
                            });
                        } else done(0);
                    });
                }
            });
        }
        page(0);
    }
    function captureAbout() {
        const folder = arg("--capture-about");
        io({
            op: "mkdir",
            path: folder
        });
        click("aboutButton");
        after(500, function () {
            const about = find("aboutDialog");
            require(about.opened, "About button failed");
            capture(about, folder + "/about.png");
            click("licenseButton");
            after(400, function () {
                const license = find("licenseDialog");
                require(license.opened, "License failed");
                capture(license, folder + "/license.png");
                about.close();
                after(300, function () {
                    require(!about.visible && !license.visible, "Child dialog survived About close");
                    about.open();
                    after(200, function () {
                        license.open();
                        after(300, function () {
                            window.close();
                        });
                    });
                });
            });
        });
    }
    function captureCredentials() {
        window.showCredentialPrompt();
        after(300, function () {
            const field = find("passwordField"), dialog = find("credentialsDialog");
            require(field.horizontalAlignment === TextInput.AlignLeft && field.rightPadding > field.leftPadding,
                "Password text and reveal-button spacing must stay left-to-right");
            require(field._rightActionsRow.mapToItem(field, 0, 0).x >= field.width / 2,
                "Password reveal control must remain on the right");
            field.text = "FNRDP masking check";
            require(!find("savePasswordCheck").checked && field.echoMode === 2 && field.passwordMaskDelay === 0, "Unsafe password default");
            require(dialog.title === rdp.config.computer, "Credential dialog host title differs");
            field.showPassword = true;
            require(field.echoMode === 0, "Eye did not reveal");
            field.showPassword = false;
            capture(dialog, arg("--capture-credentials"), function() {
                field.text = "";
                done(0);
            });
        });
    }
    function checkCredentialsResize() {
        const folder = arg("--check-credentials-resize");
        io({ op: "mkdir", path: folder });
        rdp.setOption("computer", "192.168.0.24");
        rdp.setOption("username", "user");
        window.showCredentialPrompt();
        const dialog = find("credentialsDialog");
        after(500, function () {
            capture(dialog, folder + "/default.png");
            dialog.errorMessage = qsTranslate("FNRDP", "The server rejected the sign-in. Check your user name and password.");
            after(400, function () {
                capture(dialog, folder + "/error.png");
                const nativeWindow = dialog.contentItem.Window.window;
                let sizingCheck = 0;
                function fixedSize() {
                    sizingCheck++;
                    require(nativeWindow.minimumWidth === dialog.width && nativeWindow.maximumWidth === dialog.width
                        && nativeWindow.minimumHeight === dialog.height && nativeWindow.maximumHeight === dialog.height,
                        "Credential window is not fixed to its contents at check " + sizingCheck
                        + ": " + nativeWindow.minimumWidth + "x" + nativeWindow.minimumHeight + " / "
                        + nativeWindow.maximumWidth + "x" + nativeWindow.maximumHeight + " / " + dialog.width + "x" + dialog.height);
                    require(nativeWindow.width === dialog.width && nativeWindow.height === dialog.height, "Credential window and content sizes differ");
                    require(!(nativeWindow.flags & Qt.WindowMaximizeButtonHint), "Credential window has a maximize control");
                }
                fixedSize();
                nativeWindow.width += 100;
                nativeWindow.height += 100;
                after(600, function () {
                    fixedSize();
                    function fits() {
                        require(find("credentialForm").scale === 1, "Credentials were scaled instead of fitted");
                        for (const name of ["credentialsConnectingHeading", "credentialUsernameField", "passwordField", "savePasswordCheck", "credentialErrorMessage", "credentialOkButton", "credentialCancelButton"]) {
                            const item = find(name);
                            require(item.visible, "Missing credential element: " + name);
                            const start = item.mapToItem(dialog.contentItem, 0, 0), end = item.mapToItem(dialog.contentItem, item.width, item.height);
                            require(start.x >= -1 && start.y >= -1 && end.x <= dialog.contentItem.width + 1 && end.y <= dialog.contentItem.height + 1, "Credential element clipped: " + name);
                            if (name === "credentialUsernameField" || name === "passwordField")
                                require(end.x - start.x >= 96 && end.y - start.y >= 24, "Credential field too small: " + name);
                        }
                    }
                    fits();
                    const headingTop = find("credentialsConnectingHeading").mapToItem(dialog.contentItem, 0, 0).y;
                    require(headingTop < 1, "Credential form has excess top spacing");
                    const error = find("credentialErrorMessage"), ok = find("credentialOkButton");
                    const errorBottom = error.mapToItem(dialog.contentItem, 0, error.height).y;
                    require(ok.mapToItem(dialog.contentItem, 0, 0).y - errorBottom <= 24, "Excess spacing between error and buttons");
                    const buttonBottom = ok.mapToItem(dialog.contentItem, 0, ok.height).y;
                    require(dialog.contentItem.height - buttonBottom <= 24, "Excess empty space below buttons at the minimum size");
                    capture(dialog, folder + "/fitted-error.png");
                    click("savePasswordCheck");
                    require(find("savePasswordCheck").checked, "Fitted checkbox did not check");
                    capture(dialog, folder + "/fitted-checked.png");
                    click("savePasswordCheck");
                    require(!find("savePasswordCheck").checked, "Fitted checkbox did not uncheck");
                    rdp.setOption("computer", "rdp-gateway.production.operations.eu-west.corporate.example.com:3390");
                    dialog.errorMessage = "The server rejected the sign-in. Check your user name, password, domain and the remote computer's sign-in settings, then try again.";
                    after(400, function () {
                        fits();
                        fixedSize();
                        capture(dialog, folder + "/fitted-long-text.png");
                        nativeWindow.width = 240;
                        nativeWindow.height = 240;
                        after(300, function () {
                            fixedSize();
                            fits();
                            const largerHeight = dialog.height;
                            dialog.errorMessage = "";
                            rdp.setOption("computer", "192.168.0.24");
                            after(400, function () {
                                fixedSize();
                                require(dialog.height < largerHeight, "Credential window did not shrink after its message cleared");
                                const field = find("passwordField");
                                field.text = "FNRDP cancellation check";
                                field.showPassword = true;
                                dialog.reject();
                                after(400, function () {
                                    require(!dialog.opened && field.text === "" && !field.showPassword, "Cancelled credentials were retained");
                                    done(0);
                                });
                            });
                        });
                    });
                });
            });
        });
    }
    function checkLauncherEnter() {
        if (arg("--check-launcher-enter") === "toggle") window.toggleOptions();
        after(300, function () {
            until(function () { return !passwords.busy; }, function () {
                const box = find(window.optionsExpanded ? "computerField" : "compactComputerField");
                require(box.contentItem.activeFocus, "Fresh launcher did not focus the computer editor");
                require(window.activeFocusItem === box.contentItem, "Keyboard input does not reach the computer editor");
                qtBridge.key(window.activeFocusItem, Qt.Key_A, 38, true, Qt.ControlModifier);
                qtBridge.key(window.activeFocusItem, Qt.Key_A, 38, false, Qt.ControlModifier);
                require(box.contentItem.selectedText === box.editText, "Keyboard selection did not reach the computer text");
                const key = arg("--check-launcher-enter") === "keypad" ? Qt.Key_Enter : Qt.Key_Return;
                qtBridge.key(window.activeFocusItem, key, 36, true);
                qtBridge.key(window.activeFocusItem, key, 36, false);
                require(rdp.state === "connecting" || rdp.state === "error" || credentialRequested,
                    "Enter did not attempt a connection");
                done(0);
            });
        });
    }
    function checkLauncherReturn() {
        const cases = [
            { expanded: false, cancel: false }, { expanded: true, cancel: false },
            { expanded: false, cancel: true }, { expanded: true, cancel: true }
        ];
        function run(index) {
            if (index === cases.length) { done(0); return; }
            const test = cases[index];
            if (window.optionsExpanded !== test.expanded) window.toggleOptions();
            find("settingsTabs").currentIndex = test.expanded ? 4 : 0;
            rdp.setOption("computer", "127.0.0.1:9");
            rdp.setOption("username", "launcher-focus-fixture");
            rdp.setOption("reconnect", "0");
            after(300, function () {
                rdp.connectToHost("", false, false);
                // Exercise restoration from the session scene, without
                // authenticating to or displacing a real desktop session.
                window.connectedView = true;
                if (test.cancel) rdp.disconnectFromHost();
                until(function () { return rdp.state === "error" || rdp.state === "disconnected"; }, function () {
                    after(350, function () {
                        const error = find("connectionErrorDialog");
                        if (error.opened) {
                            require(window.launcherFocusPending, "Launcher focus was consumed before the error dialog closed");
                            error.close();
                        }
                        after(350, function () {
                            const box = find(test.expanded ? "computerField" : "compactComputerField");
                            require(!window.connectedView && !window.launcherFocusPending, "Launcher focus was not restored");
                            require(box.contentItem.activeFocus && window.activeFocusItem === box.contentItem,
                                "Returned launcher did not focus the Computer text editor");
                            require(!test.expanded || find("settingsTabs").currentIndex === 0,
                                "Computer editor remained on a hidden settings page");
                            qtBridge.key(box.contentItem, Qt.Key_A, 38, true, Qt.ControlModifier);
                            qtBridge.key(box.contentItem, Qt.Key_A, 38, false, Qt.ControlModifier);
                            require(box.contentItem.selectedText === box.editText, "Returned editor did not receive keyboard selection");
                            console.log("PASS launcher return", JSON.stringify(test));
                            run(index + 1);
                        });
                    });
                });
            });
        }
        until(function () { return !passwords.busy; }, function () { run(0); });
    }
    function checkInformationPin() {
        const dialog = find("connectionInformationDialog"), nativeWindow = find("connectionInformationWindow");
        function outsideClick() {
            qtBridge.mouse(window, 0, Qt.point(5, 5), 0);
            qtBridge.mouse(window, 1, Qt.point(5, 5), 1);
            qtBridge.mouse(window, 2, Qt.point(5, 5), 0);
        }
        dialog.open();
        until(function() { return dialog.opened && nativeWindow.active; }, function() {
            click("connectionInformationPinButton");
            require(dialog.pinned && !nativeWindow.closeOnFocusLoss, "Pin did not disable focus-loss dismissal");
            require(!find("connectionInformationOutsideArea").visible, "Pinned dialog still intercepts outside clicks");
            outsideClick();
            after(200, function() {
                require(dialog.opened, "Pinned information closed after an outside click");
                nativeWindow.requestActivate();
                capture(dialog, arg("--check-info-pin") + "/pinned.png", function() {
                    click("connectionInformationPinButton");
                    require(!dialog.pinned && nativeWindow.closeOnFocusLoss, "Unpin did not restore focus-loss dismissal");
                    outsideClick();
                    until(function() { return !dialog.opened && !nativeWindow.visible; }, function() {
                        io({op:"write", path:arg("--check-info-pin") + "/result.txt", text:"PASS pinned ignores outside clicks; unpinned closes"});
                        done(0);
                    });
                });
            });
        });
    }
    function checkErrorDialogs() {
        const results = [];
        io({op:"write", path:arg("--check-error-dialogs") + "/failure.txt", text:""});
        const cases = [
            {name:"connectionErrorDialog", window:"connectionErrorWindow", button:"connectionErrorOkButton", icon:"connectionErrorTitleBarIcon"},
            {name:"vaultErrorDialog", window:"vaultErrorWindow", button:"vaultErrorOkButton", icon:"vaultErrorTitleBarIcon"}
        ];
        const keys = [Qt.Key_Return, Qt.Key_Enter, Qt.Key_Escape];
        function run(index) {
            if (index === cases.length * keys.length) { done(0); return; }
            const test = cases[Math.floor(index / keys.length)];
            const dialog = find(test.name), nativeWindow = find(test.window);
            dialog.message = qsTranslate("FNRDP", "This session was disconnected because another connection was made to the same remote computer using the same user account.\n%1").arg("ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION");
            dialog.open();
            until(function() { return dialog.opened && nativeWindow.active && find(test.button).activeFocus; }, function() {
                require(dialog.title === "FNRDP" && nativeWindow.title === "FNRDP", "Error dialog is not branded FNRDP");
                require(find(test.icon).visible && find(test.icon).source === "fnrdp-remote-desktop", "Missing title icon");
                const folder = arg("--check-error-dialogs");
                const button = find(test.button), key = keys[index % keys.length];
                function dismiss() {
                    qtBridge.key(button, key, 0, true, key === Qt.Key_Enter ? Qt.KeypadModifier : 0, true);
                    qtBridge.key(button, key, 0, false, key === Qt.Key_Enter ? Qt.KeypadModifier : 0, true);
                    until(function() { return !dialog.opened && !nativeWindow.visible; }, function() {
                        results.push({dialog:test.name, key:key, focused:true, dismissed:true});
                        io({op:"write", path:folder + "/results.json", text:JSON.stringify(results)});
                        console.log("PASS error dialog", test.name, key);
                        after(150, function() { run(index + 1); });
                    });
                }
                if (folder && index % keys.length === 0)
                    capture(dialog, folder + "/" + test.name + ".png", dismiss);
                else dismiss();
            });
        }
        until(function() { return !passwords.busy; }, function() { run(0); });
    }
    function checkLoadingAnimation() {
        const gear = find("connectionLoadingGear"), icon = find("connectionLoadingGearIcon");
        const progress = find("connectionProgressDialog"), originalScreen = window.screen;
        let samples = [], collecting = false;
        function record() {
            if (collecting) samples.push({ time: gear.lastRotationMs, observed: Date.now(), angle: icon.rotation });
        }
        icon.rotationChanged.connect(record);
        window.connectedView = true;
        gear.running = true;
        progress.open();
        after(250, function () {
            require(gear.visible && progress.visible, "Loading indicator is not visible");
            collecting = true;
            after(700, function () {
                if (Qt.application.screens.length > 1) window.screen = Qt.application.screens[1];
            });
            after(1400, function () {
                // A busy UI must skip obsolete frames, never replay them.
                const start = Date.now();
                while (Date.now() - start < 125) {}
            });
            after(2800, function () {
                collecting = false;
                require(samples.length > 20, "Loading indicator did not animate");
                let travel = 0, shortest = Infinity;
                for (let i = 1; i < samples.length; ++i) {
                    const elapsed = samples[i].time - samples[i - 1].time;
                    shortest = Math.min(shortest, elapsed);
                    require(elapsed >= 17, "Loading indicator exceeded 60 updates per second: " + elapsed + "ms");
                    const recent = samples.filter(sample => sample.observed <= samples[i].observed
                        && sample.observed > samples[i].observed - 1000);
                    require(recent.length <= 60, "Loading indicator exceeded 60 displayed updates in one second");
                    travel += (samples[i].angle - samples[i - 1].angle + 360) % 360;
                }
                const span = samples[samples.length - 1].time - samples[0].time;
                require(Math.abs(travel - span * (360 / 900)) < 1, "Loading indicator did not keep a 900 ms revolution");
                console.log("PASS loading cadence:", samples.length, "updates in", span, "ms; shortest interval", shortest, "ms");
                window.hide();
                after(150, function () {
                    const paused = icon.rotation;
                    after(200, function () {
                        require(window.visibility === Window.Hidden, "Test window did not hide");
                        require(icon.rotation === paused, "Hidden window's loading indicator kept animating");
                        window.showNormal();
                        after(250, function () {
                            require(icon.rotation > 0 && icon.rotation < 130, "Restored loading indicator raced through missed frames");
                            gear.running = false;
                            const stopped = icon.rotation;
                            after(150, function () {
                                require(icon.rotation === stopped, "Stopped loading indicator kept animating");
                                gear.running = true;
                                progress.close();
                                after(250, function () {
                                    require(!gear.visible, "Closed dialog retained a visible loading indicator");
                                    const hidden = icon.rotation;
                                    after(150, function () {
                                        require(icon.rotation === hidden, "Hidden loading indicator kept animating");
                                        icon.rotationChanged.disconnect(record);
                                        window.screen = originalScreen;
                                        done(0);
                                    });
                                });
                            });
                        });
                    });
                });
            });
        });
    }
    function checkControls() {
        rdp.setOption("computer", "[2001:db8:abcd:1234:5678:9abc:def0:1234]:3390");
        const box = find(window.optionsExpanded ? "computerField" : "compactComputerField");
        after(300, function () {
            require(box.editText === rdp.config.computer, "Computer text lost typed IPv6");
            require(box.width > 300, "Computer field too narrow");
            click(box.objectName + "HistoryButton");
            after(300, function () {
                require(box.popup.opened, "Recent connections popup failed");
                click(box.objectName + "HistoryButton");
                after(300, function () {
                    require(!box.popup.visible, "Recent connections button did not close the popup");
                    done(0);
                });
            });
        });
    }
    function checkPlaybackPopup() {
        const dialog = find("quickSettingsDialog"), mode = find("quickAudioPlaybackMode");
        window.connectedView = true;
        // Exercise the real dialog and its input while remaining offline.
        find("quickSettingsTabs").enabled = true;
        find("quickSettingsTabs").currentIndex = 1;
        find("quickSettingsPages").enabled = true;
        const previous = rdp.config.audio;
        let checks = 0;
        function openChoices() {
            if (has("--native-playback-input")) {
                const point = mode.mapToGlobal(Qt.point(mode.width / 2, mode.height / 2));
                console.log("PLAYBACK_CLICK", Math.round(point.x), Math.round(point.y));
            } else click(mode.objectName);
        }
        function open() {
            dialog.open();
            after(350, function () {
                const selectorPosition = mode.mapToGlobal(Qt.point(0, 0));
                openChoices();
                after(700, function () {
                    require(dialog.opened && mode.popup.opened, "Playback choices closed immediately after opening: dialog="
                        + dialog.opened + " popup=" + mode.popup.opened + " children=" + find("quickSettingsWindow").childPopupCount);
                    require(mode.popup.contentItem.mapToItem(mode, Qt.point(0, 0)).y >= mode.height,
                        "Playback choices opened above selector: offset=" + mode.popup.contentItem.mapToItem(mode, Qt.point(0, 0)).y
                        + " selectorHeight=" + mode.height + " popupY=" + mode.popup.y + " popupHeight=" + mode.popup.height
                        + " windowHeight=" + find("quickSettingsWindow").height);
                    require(mode.popup.popupType === Popup.Window,
                        "Playback choices must be able to extend beyond Quick Settings");
                    require(mode.popup.contentItem.height >= mode.count * mode.popupRowHeight,
                        "Playback choices were constrained by the Quick Settings bounds");
                    const openedPosition = mode.mapToGlobal(Qt.point(0, 0));
                    require(Math.abs(openedPosition.x - selectorPosition.x) < 2
                        && Math.abs(openedPosition.y - selectorPosition.y) < 2,
                        "Opening playback choices moved the controls");
                    if (checks === 0 && has("--playback-screenshot"))
                        capture(find("quickSettingsWindow"), arg("--playback-screenshot"));
                    click(mode.objectName);
                    require(dialog.opened && !mode.popup.visible,
                        "Clicking the playback button again did not close its list");
                    click(mode.objectName);
                    require(mode.popup.visible, "Playback list did not reopen after toggle-close");
                    const choice = mode.popup.itemAt(1);
                    require(choice && choice.visible, "Playback choice is not visible");
                    qtBridge.click(choice);
                    after(250, function () {
                        require(dialog.opened && !mode.popup.opened, "Playback selection changed the wrong popup: dialog="
                            + dialog.opened + " list=" + mode.popup.opened + " audio=" + rdp.config.audio);
                        require(rdp.config.audio === "1", "Playback selection did not reach the settings");
                        openChoices();
                        after(200, function () {
                            const focus = mode.popup.contentItem.Window.window.activeFocusItem;
                            qtBridge.key(focus, Qt.Key_Escape, 9, true, 0, true);
                            qtBridge.key(focus, Qt.Key_Escape, 9, false, 0, true);
                            after(200, function () {
                                require(dialog.opened && !mode.popup.opened, "Escape changed the wrong popup: dialog="
                                    + dialog.opened + " list=" + mode.popup.opened);
                                dialog.close();
                                checks += 1;
                                if (checks < Qt.application.screens.length) {
                                    window.screen = Qt.application.screens[checks];
                                    after(200, open);
                                } else {
                                    rdp.setOption("audio", previous);
                                    console.log("PASS playback list selection and Escape on", checks, "monitors");
                                    done(0);
                                }
                            });
                        });
                    });
                });
            });
        }
        open();
    }
    function checkSavedLogin() {
        const host = rdp.config.computer, user = rdp.config.username, domain = rdp.config.domain;
        require(rdp.usernameSaved && user !== "", "Saved-login fixture missing");
        const name = window.optionsExpanded ? "usernameField" : "compactUsernameField";
        require(!find(name).visible && find(name + "ChangeButton").visible, "Saved account Change button missing");
        const savedName = find(name + "SavedName"), change = find(name + "ChangeButton");
        require(Math.abs(change.x - savedName.x - savedName.width - savedName.parent.spacing) < 2,
            "Change button is not beside the saved user name");
        click(name + "ChangeButton");
        require(!rdp.usernameSaved && find(name).visible, "Change did not reveal field");
        rdp.setOption("computer", "192.0.2.193");
        require(rdp.config.username === "" && rdp.config.domain === "", "Account leaked to new address");
        rdp.setOption("computer", host);
        require(rdp.usernameSaved && rdp.config.username === user && rdp.config.domain === domain, "Account did not restore");
        done(0);
    }
    function checkHistory() {
        const entries = Array.from(rdp.recentComputers);
        require(entries.length === 8, "History must have eight entries");
        const box = find(window.optionsExpanded ? "computerField" : "compactComputerField");
        rdp.setOption("computer", entries[0]);
        after(600, function () {
            click(box.objectName + "HistoryButton");
            after(400, function () {
                capture(box.popup, arg("--check-history"), function () {
                    const pin = qtBridge.find(box.popup.contentItem, "pinRecentConnectionButton");
                    require(pin && !pin.pinned, "Missing history pin");
                    qtBridge.click(pin);
                    after(300, function () {
                        require(rdp.pinnedComputers.indexOf(entries[0]) >= 0, "Pin failed");
                        click(box.objectName + "HistoryButton");
                        after(300, removePinned);
                    });
                });
                function removePinned() {
                    const remove = qtBridge.find(box.popup.contentItem, "removeRecentConnectionButton");
                    require(remove && remove.computer === entries[0], "History remove button missing");
                    qtBridge.click(remove);
                    after(400, function () {
                        require(rdp.recentComputers.length === 7 && rdp.recentComputers.indexOf(entries[0]) < 0 && rdp.config.username === "", "History removal retained details");
                        require(rdp.pinnedComputers.length === 0, "Forget kept pin");
                        done(0);
                    });
                }
            });
        });
    }
    function checkScrolling() {
        window.optionsExpanded = true;
        window.applyWindowLimits();
        find("settingsTabs").currentIndex = 2;
        // Let the launcher's queued initial fit finish before intentionally
        // constraining this disposable test window to exercise overflow.
        after(500, function () {
            window.restoringLayout = true;
            window.minimumHeight = 400;
            window.maximumHeight = 400;
            window.height = 400;
            after(500, function () {
                const scroll = find("resourcesScrollView").contentItem;
                require(scroll.interactive && scroll.contentHeight > scroll.height, "No overflowing interactive view: window=" + window.height + ", view=" + scroll.height + ", content=" + scroll.contentHeight + ", interactive=" + scroll.interactive);
                scroll.contentY = 0;
                qtBridge.wheel(scroll, 0, -120, false);
                after(400, function () {
                    require(scroll.contentY > 0, "Wheel scrolling failed");
                    const first = scroll.contentY;
                    qtBridge.wheel(scroll, 0, 30, true);
                    after(400, function () {
                        require(scroll.contentY < first, "Touchpad direction failed");
                        qtBridge.wheel(scroll, 0, 2000, true);
                        after(500, function () {
                            require(Math.abs(scroll.contentY) < 1, "Upper bound failed");
                            const start = scroll.mapToItem(window.contentItem, 8, scroll.height * 0.8);
                            qtBridge.touch(window, 0, start);
                            after(50, function () {
                                qtBridge.touch(window, 1, Qt.point(start.x, start.y - 20));
                                after(50, function () {
                                    qtBridge.touch(window, 1, Qt.point(start.x, start.y - 60));
                                    after(50, function () {
                                        qtBridge.touch(window, 2, Qt.point(start.x, start.y - 60));
                                        after(700, function () {
                                            require(scroll.contentY > 0 && scroll.contentY <= scroll.contentHeight - scroll.height + 1, "Native touch/bounds failed");
                                            done(0);
                                        });
                                    });
                                });
                            });
                        });
                    });
                });
            });
        });
    }
    function checkBar() {
        const folder = arg("--check-connection-bar");
        function captureGrips(dock, panel, edge, finished) {
            function hover(index) {
                const grip = find(index === 0 ? "connectionBarResizeLeft" : "connectionBarResizeRight");
                qtBridge.mouse(grip.Window.window, 0, grip.mapToItem(null, grip.width / 2, grip.height / 2), 0);
                after(100, function () {
                    require(grip.containsMouse, "Resize grip hover failed");
                    capture(panel, folder + "/" + edge + (index === 0 ? "-resize-start.png" : "-resize-end.png"));
                    const point = grip.mapToItem(null, grip.width / 2, grip.height / 2);
                    const length = dock.barLength, delta = index === 0 ? -24 : 24;
                    qtBridge.mouse(grip.Window.window, 1, point, 1);
                    const destination = Qt.point(point.x + (dock.sideEdge ? 0 : delta), point.y + (dock.sideEdge ? delta : 0));
                    qtBridge.mouse(grip.Window.window, 0, destination, 1);
                    after(100, function () {
                        require(dock.resizing && dock.barLength > length, "Resize grip failed to extend the bar");
                        capture(panel, folder + "/" + edge + (index === 0 ? "-drag-start.png" : "-drag-end.png"));
                        qtBridge.mouse(grip.Window.window, 2, destination, 0);
                        require(!dock.resizing, "Resize grip remained pressed");
                        if (index === 0) hover(1);
                        else finished();
                    });
                });
            }
            hover(0);
        }
        io({
            op: "mkdir",
            path: folder
        });
        rdp.setOption("computer", "DESKTOP-D61H0EF");
        window.connectedView = true;
        window.width = 1100;
        window.height = 650;
        after(400, function () {
            const dock = find("connectionBarDock"), panel = find("connectionToolbar"), host = find("connectionBarHost");
            dock.pinned = true;
            require(Math.abs(dock.barLength - dock.minimumLength) < 1, "Bar did not start at minimum");
            capture(window, folder + "/top.png");
            const edges = ["left", "right", "bottom", "top"];
            function edge(i) {
                dock.restore({
                    edge: edges[i],
                    offset: 0.5,
                    width: 0,
                    pinned: true
                });
                after(250, function () {
                    require(dock.edge === edges[i], "Dock edge differs");
                    require(panel.x >= -1 && panel.y >= -1 && panel.x + panel.width <= dock.width + 1 && panel.y + panel.height <= dock.height + 1, "Bar outside bounds");
                    require(Math.abs(host.rotation) === (i < 2 ? 90 : 0), "Side hostname not vertical");
                    capture(window, folder + "/" + edges[i] + ".png");
                    captureGrips(dock, panel, edges[i], function () {
                        if (i < 3)
                            edge(i + 1);
                        else {
                            dock.pinned = false;
                            qtBridge.mouse(window, 0, Qt.point(window.width / 2, window.height / 2), 0);
                            after(2500, function () {
                                require(!dock.panel.visible, "Unpinned bar did not hide");
                                require(find("connectionBarRevealLine").visible, "Reveal line absent");
                                dock.hideHandle = true;
                                after(200, function () {
                                    require(!find("connectionBarRevealLine").visible, "Reveal-line preference failed");
                                    dock.reveal();
                                    after(250, function () {
                                        capture(window, folder + "/revealed.png");
                                        window.requestDisconnect();
                                        after(300, function () {
                                            capture(find("disconnectDialog"), folder + "/disconnect-confirmation.png");
                                            done(0);
                                        });
                                    });
                                });
                            });
                        }
                    });
                });
            }
            edge(0);
        });
    }
    function live() {
        const out = launch.output;
        if (has("--ui-agent") && !has("--exercise-files") && !has("--exercise-images")) {
            const view = find("remoteSurface");
            qtBridge.mouse(view.Window.window, 0, view.mapToItem(null, view.width / 2, view.height / 2), 0);
            after(1200, function () { capture(window, out); });
            return;
        }
        if (has("--exercise-images")) {
            liveImages();
            return;
        }
        if (has("--exercise-files") || has("--exercise-files-large")) {
            liveFiles();
            return;
        }
        if (has("--exercise-quick-settings")) {
            liveQuick();
            return;
        }
        if (has("--exercise")) {
            liveText();
            return;
        }
        if (has("--capture-connection-info")) {
            const dialog = find("connectionInformationDialog");
            dialog.open();
            after(500, function () {
                require(rdp.networkQuality.latencyMs >= 0, "No measured ping");
                capture(dialog, out, function() {
                    if (!has("--keep-open")) done(0);
                });
            });
            return;
        }
        // Wake an idle remote display before capturing its actual desktop.
        const view = find("remoteSurface");
        qtBridge.mouse(view.Window.window, 0, view.mapToItem(null, view.width / 2, view.height / 2), 0);
        after(3000, function () {
            capture(window, out);
            require(rdp.remoteWidth > 0 && rdp.remoteHeight > 0, "No remote framebuffer");
            rdp.sendWindowsKey();
            after(1500, function () {
                capture(window, out + ".input.png");
                rdp.sendWindowsKey();
                if (has("--check-native-pixels")) {
                    checkNativePixels();
                    if (has("--check-monitor-hotplug"))
                        checkLiveHotplug();
                    else
                        checkRestoredPixels();
                } else if (!has("--keep-open"))
                    done(0);
            });
        });
    }
    function startAgent() {
        const folder = arg("--ui-agent");
        let previous = -1;
        function snapshot() {
            const about = find("aboutButton"), position = about.mapToGlobal(about.width / 2, about.height / 2);
            const surface = find("remoteSurface"), viewport = surface.viewport;
            return { clipboard: qtBridge.clipboard, state: rdp.state,
                vault: { busy: passwords.busy, message: passwords.message, warningVisible: find("vaultErrorDialog").opened },
                connectionProgressVisible: window.connectionProgressVisible,
                waitingDialog: {
                    visible: find("connectionProgressDialog").visible,
                    opened: find("connectionProgressDialog").opened,
                    popupType: find("connectionProgressDialog").popupType,
                    width: find("connectionProgressDialog").width,
                    height: find("connectionProgressDialog").height
                },
                surfaceSize: { width: surface.width, height: surface.height, autoResize: surface.autoResize, managerFullscreen: displays.fullscreen },
                capabilities: rdp.sessionCapabilities, width: window.width, height: window.height,
                remoteResolutions: displays.remoteResolutions,
                resolutionLabels: Array.from({length: find("quickResolutionSummary").count},
                    (_, i) => find("quickResolutionSummary").itemAt(i).text),
                authentication: window.authenticationMethod,
                viewport: { x: viewport.x, y: viewport.y, width: viewport.width, height: viewport.height },
                pixelRatio: displayPlatform.pixelRatio(window), hostScreens: displayPlatform.screens,
                projections: displays.views.map(function (view) {
                    const crop = view.item.viewport;
                    return { screen: view.name, x: crop.x, y: crop.y, width: crop.width, height: crop.height,
                        windowScreen: view.window.screen.name, windowWidth: view.window.width,
                        windowHeight: view.window.height, windowScale: displayPlatform.pixelRatio(view.window),
                        visibility: view.window.visibility, visible: view.window.visible, active: view.window.active,
                        barVisible: view.item.barVisible, barPaintVisible: view.item.barPaintVisible,
                        waitingTintVisible: view.window === window ? find("connectionProgressDialog").visible : view.window.waitingTintVisible };
                }),
                shortcuts: displays.shortcutStatus,
                mouseCapture: displays.mouseCapture, graphics: window.graphicsStatus,
                graphicsDetailsVisible: find("fnrdpGraphicsDetails").visible,
                windowActive: window.active, remoteFocused: find("remoteSurface").activeFocus,
                networkSessionFocused: displays.networkSessionFocused,
                remoteWidth: rdp.remoteWidth, remoteHeight: rdp.remoteHeight,
                fullscreen: window.visibility === Window.FullScreen,
                windowVisibility: window.visibility,
                visibilityHistory: check.visibilityHistory,
                barWindowControls: ["connectionBarMinimizeButton", "connectionBarFullscreenButton", "connectionBarDisconnectButton"].map(function(name) { return {name:name, visible:find(name).visible}; }),
                monitorCount: displays.monitorCount, hostMonitorCount: displays.hostMonitorCount,
                config: rdp.config, ping: rdp.networkQuality.latencyMs,
                traffic: qtBridge.io({ op: "traffic-info" }).value,
                trafficLabels: [find("downloadRateLabel").text, find("uploadRateLabel").text],
                launcher: { expanded: window.optionsExpanded, tab: find("settingsTabs").currentIndex,
                    computerFocused: find(window.optionsExpanded ? "computerField" : "compactComputerField").contentItem.activeFocus,
                    connectedView: window.connectedView, saved: window.launcherBeforeSession,
                    visibility: window.visibility, persisted: rdp.windowState,
                    minimumWidth: window.minimumWidth, maximumWidth: window.maximumWidth,
                    minimumHeight: window.minimumHeight, maximumHeight: window.maximumHeight },
                position: { x: window.x, y: window.y, screen: window.screen.name },
                reconnectRequired: rdp.reconnectRequired, aboutOpen: find("aboutDialog").opened,
                aboutPosition: { x: position.x, y: position.y } };
        }
        io({ op: "write", path: folder + "/ready.json", text: JSON.stringify(snapshot()) });
        function poll() {
            const reply = qtBridge.io({ op: "read", path: folder + "/command.json" });
            if (!reply.error) {
                const command = JSON.parse(reply.value);
                if (command.seq !== undefined && command.seq !== previous) {
                    previous = command.seq;
                    let result = null;
                    switch (command.action) {
                    case "clipboard": window.requestActivate(); qtBridge.setClipboard(command.value); break;
                    case "pattern": window.requestActivate(); qtBridge.setClipboard({ image: io({ op: "image-pattern" }) }); break;
                    case "option": rdp.setOption(command.key, command.value); break;
                    case "restore": window.showNormal(); after(300, function () { window.width = command.width; window.height = command.height; }); break;
                    case "resolution": result = rdp.setRemoteResolution(command.width, command.height); break;
                    case "resize-current": rdp.resizeDesktop(window.width, window.height, displayPlatform.pixelRatio(window)); break;
                    case "monitor-layout": rdp.setMonitorScreens(command.monitors); break;
                    case "fullscreen": displays.startFullscreen(); break;
                    case "toggle-fullscreen": window.toggleFullscreen(); break;
                    case "native-window-state": {
                        const view = displays.views.find(v => v.name === command.screen);
                        require(view !== undefined, "Requested client monitor is missing");
                        if (command.minimized) view.window.showMinimized();
                        else { view.window.showFullScreen(); view.window.requestActivate(); }
                        break;
                    }
                    case "disconnect": rdp.disconnectFromHost(); break;
                    case "confirmation": rdp.setDisconnectConfirmation(command.enabled); break;
                    case "maximize": window.showMaximized(); break;
                    case "minimize": window.showMinimized(); break;
                    case "scroll": { const view = find(command.name).contentItem; view.contentY = Math.max(0, Math.min(Number(command.y), view.contentHeight - view.height)); break; }
                    case "tab": find("settingsTabs").currentIndex = command.index; break;
                    case "quick": find("quickSettingsDialog").open(); break;
                    case "info": find("connectionInformationDialog").open(); break;
                    case "click": click(command.name, command.parent ? find(command.parent) : null, command.animate); break;
                    case "focus": find(command.name).forceActiveFocus(); break;
                    case "field": find(command.name).text = command.text; break;
                    case "pointer": { const item = find(command.name); result = { x: item.mouseX, y: item.mouseY, over: item.containsMouse }; break; }
                    case "close": find(command.name).close(); break;
                    case "mouse": qtBridge.mouse(window, command.kind, Qt.point(command.x, command.y), command.buttons || 0); break;
                    case "reconnect": window.reconnectWithSettings(); break;
                    case "key": key(command.qt, command.scan, command.modifiers || 0); break;
                    case "raw-key": rdp.key(command.scan,command.down,false); break;
                    case "relative-move": rdp.mouse(0x20800,command.x,command.y); break;
                    case "remote-mouse": rdp.mouse(command.flags,command.x,command.y); break;
                    case "remote-drag": {
                        const started = Date.now();
                        const duration = Math.max(1000, Math.min(60000, Number(command.duration || 15000)));
                        let x = Number(command.x), y = Number(command.y);
                        rdp.mouse(0x0800, x, y);
                        rdp.mouse(0x9000, x, y);
                        function move() {
                            const elapsed = Date.now() - started;
                            if (rdp.state !== "connected" || elapsed >= duration) {
                                rdp.mouse(0x1000, x, y);
                                return;
                            }
                            const phase = elapsed * 2 * Math.PI / 3000;
                            x = Math.round(Number(command.x) + Number(command.dx || 300) * Math.sin(phase));
                            y = Math.round(Number(command.y) + Number(command.dy || 100) * Math.sin(phase * 2));
                            rdp.mouse(0x0800, x, y);
                            after(Math.max(1, Number(command.interval || 8)), move);
                        }
                        move();
                        break;
                    }
                    case "type": rdp.pasteText(command.text); break;
                    case "command": check.command(command.text); break;
                    case "drop": result = qtBridge.drop(find("remoteSurface"), command.path); break;
                    case "capture": capture(command.name ? find(command.name) : window, command.path); break;
                    case "save-framebuffer": io({op:"write",path:command.path,text:qtBridge.framebuffer(rdp)}); break;
                    case "capture-monitors": {
                        io({ op: "mkdir", path: command.path });
                        result = displays.views.map(function(view) {
                            const path = command.path + "/" + view.name.replace(/[^A-Za-z0-9_-]/g, "_") + ".png";
                            capture(view.window, path);
                            return { screen: view.name, path: path, width: view.window.width, height: view.window.height };
                        });
                        break;
                    }
                    case "monitor-mouse": {
                        const view = displays.views.find(v => v.name === command.screen);
                        require(view !== undefined, "Requested client monitor is missing");
                        if (command.kind === 1) view.window.requestActivate();
                        qtBridge.mouse(view.window, command.kind, Qt.point(command.x, command.y), command.buttons || 0);
                        break;
                    }
                    case "monitor-size": {
                        const view = displays.views.find(v => v.name === command.screen);
                        require(view !== undefined, "Requested client monitor is missing");
                        const geometry = displayPlatform.screenGeometry(view.name);
                        // A locked compositor can defer the fullscreen configure.
                        // Explicit buffer sizing keeps synthetic probes meaningful.
                        view.window.width = geometry.width;
                        view.window.height = geometry.height;
                        break;
                    }
                    case "cursor-state": result = displays.views.map(v => ({screen: v.name, cursor: v.item.remoteSurface.cursorInfo()})); break;
                    case "rebuild-monitor-views": {
                        const before = displays.views.map(v => ({screen: v.name, cursor: v.item.remoteSurface.cursorInfo()}));
                        displays.projectionKey = "";
                        displays.rebuild();
                        result = {before: before, after: displays.views.map(v => ({screen: v.name, cursor: v.item.remoteSurface.cursorInfo()}))};
                        break;
                    }
                    case "monitor-control": {
                        const view = displays.views.find(v => v.name === command.screen);
                        require(view !== undefined, "Requested client monitor is missing");
                        const item = qtBridge.find(view.window, command.name);
                        require(item && item.visible && item.enabled, "Monitor control unavailable");
                        const point = item.mapToItem(null, item.width / 2, item.height / 2);
                        result = { x: point.x, y: point.y, sameWindow: item.Window.window === view.window };
                        if (command.kind !== undefined) {
                            if (command.kind === 1) view.window.requestActivate();
                            qtBridge.mouse(view.window, command.kind, point, command.buttons || 0);
                        }
                        result.pressed = item.pressed;
                        result.down = item.down;
                        result.hovered = item.hovered;
                        break;
                    }
                    case "geometry": {
                        const dialog = find(command.name);
                        const candidate = dialog.contentItem.Window.window;
                        const nativeWindow = candidate !== window ? candidate : null;
                        result = { width: dialog.width, height: dialog.height, opened: dialog.opened, standaloneWindow: nativeWindow !== null,
                            windowScreen: nativeWindow ? nativeWindow.screen.name : null,
                            parentScreen: nativeWindow && nativeWindow.transientParent ? nativeWindow.transientParent.screen.name : null,
                            windowX: nativeWindow ? nativeWindow.x : null, windowY: nativeWindow ? nativeWindow.y : null,
                            windowActive: nativeWindow ? nativeWindow.active : false, focused: dialog.activeFocus,
                            windowFlags: nativeWindow ? nativeWindow.flags : null,
                            enabled: dialog.enabled, contentEnabled: dialog.contentItem.enabled,
                            dragStarted: nativeWindow ? nativeWindow.dragStarted : false,
                            minimumWidth: nativeWindow ? nativeWindow.minimumWidth : null, maximumWidth: nativeWindow ? nativeWindow.maximumWidth : null,
                            minimumHeight: nativeWindow ? nativeWindow.minimumHeight : null, maximumHeight: nativeWindow ? nativeWindow.maximumHeight : null,
                            minimizeButton: nativeWindow ? (nativeWindow.flags & Qt.WindowMinimizeButtonHint) !== 0 : false,
                            maximizeButton: nativeWindow ? (nativeWindow.flags & Qt.WindowMaximizeButtonHint) !== 0 : false };
                        if (command.name === "credentialsDialog") {
                            result.passwordLength = find("passwordField").text.length;
                            result.passwordVisible = find("passwordField").showPassword;
                        }
                        if (command.name === "certificateDialog")
                            result.waitingDialogVisible = find("connectionProgressDialog").visible;
                        break;
                    }
                    case "pixels": checkNativePixels(); result = true; break;
                    case "snapshot": break;
                    case "shortcuts": result = qtBridge.io({ op: "shortcut-forwarding", enabled: command.enabled }); break;
                    case "mouse-capture": if (command.release) displays.releaseMouse(); else displays.captureMouse(); break;
                    case "quit": io({ op: "write", path: folder + "/response.json", text: JSON.stringify({ seq: command.seq, result: null, snapshot: snapshot() }) }); done(0); return;
                    default: throw new Error("Unknown test-agent action");
                    }
                    const sequence = command.seq;
                    after(150, function () {
                        io({ op: "write", path: folder + "/response.json", text: JSON.stringify({ seq: sequence, result: result, snapshot: snapshot() }) });
                    });
                }
            }
            after(100, poll);
        }
        after(100, poll);
    }
    function liveText() {
        const script = io({
            op: "text-script"
        });
        io({
            op: "write",
            path: launch.output + ".ps1",
            text: "\ufeff" + script
        });
        if (!io({
            op: "env",
            name: "FNRDP_TEXT_TEST_EXTERNAL"
        })) {
            qtBridge.setClipboard({
                text: script
            });
            after(1000, function () {
                command('powershell -NoProfile -STA -Command "iex (Get-Clipboard -Raw)"');
            });
        }
        until(function () {
            return qtBridge.clipboard.remote && qtBridge.clipboard.text === "FNRDP_TEXT_TEST_READY";
        }, function () {
            qtBridge.setClipboard({
                text: "FNRDP Fluff text\nUnicode: café — שלום 🐾\nSecond line."
            });
            until(function () {
                require(!qtBridge.clipboard.text.startsWith("FNRDP_TEXT_TEST_FAILED:"), qtBridge.clipboard.text);
                return qtBridge.clipboard.remote && qtBridge.clipboard.text === "FNRDP Windows text\nUnicode: café — שלום 🐾\nSecond line.";
            }, function () {
                capture(window, launch.output);
                window.showNormal();
                window.width = 960;
                window.height = 640;
                until(function () {
                    return rdp.remoteWidth === Math.round(window.width * displayPlatform.pixelRatio(window));
                }, function () {
                    const dialog = find("connectionInformationDialog");
                    dialog.open();
                    after(300, function () {
                        require(rdp.networkQuality.latencyMs >= 0, "No measured connection latency");
                        capture(dialog, launch.output + ".info.png");
                        done(0);
                    });
                });
            }, 400);
        }, 900);
    }
    function checkRestoredPixels() {
        window.showNormal();
        window.width = 960;
        window.height = 640;
        until(function () {
            return rdp.remoteWidth === Math.round(window.width * displayPlatform.pixelRatio(window));
        }, function () {
            after(300, function () {
                checkNativePixels();
                capture(window, launch.output + ".windowed.png");
                done(0);
            });
        });
    }
    function checkLiveHotplug() {
        const count = displays.monitorCount, plan = displayPlatform.plan(true);
        require(count >= 3 && count === plan.monitors.length, "Three outputs required for live hotplug check");
        require(rdp.remoteWidth === plan.bounds.width && rdp.remoteHeight === plan.bounds.height, "Initial native monitor dimensions differ");
        io({
            op: "write",
            path: launch.output + ".ready",
            text: JSON.stringify(plan)
        });
        until(function () {
            const p = displayPlatform.plan(true);
            return displays.hostMonitorCount === count - 1 && displays.monitorCount === count - 1 && rdp.remoteWidth === p.bounds.width && rdp.remoteHeight === p.bounds.height;
        }, function () {
            after(1200, function () {
                checkNativePixels();
                require(rdp.connectionBarState.edge === "top" && rdp.connectionBarState.offset === 0.5 && rdp.connectionBarState.pinned, "Hotplug did not restore primary pinned bar");
                io({
                    op: "write",
                    path: launch.output + ".hotplug",
                    text: JSON.stringify(displayPlatform.plan(true))
                });
                checkRestoredPixels();
            });
        }, 600);
    }
    function checkNativePixels() {
        const views = displays.views.length ? displays.views : [
            {
                window: window,
                item: find("sessionView")
            }
        ];
        const frame = qtBridge.framebuffer(rdp);
        for (const view of views) {
            const v = view.item.viewport;
            const result = io({
                op: "native-pixels",
                screenshot: qtBridge.snapshot(view.window),
                frame: frame,
                viewport: {
                    x: v.x,
                    y: v.y,
                    width: v.width,
                    height: v.height
                }
            });
            require(result.exact, "Rendered pixels were filtered or scaled: " + result.matched + "/" + result.compared);
        }
    }
    function checkStableProjection() {
        window.connectedView = true;
        displays.startFullscreen();
        after(900, function () {
            const views = displays.views.slice(), dock = find("connectionBarDock");
            require(views.length > 0, "No fullscreen display views");
            dock.pinned = false;
            rdp.sessionSettingsChanged();
            after(600, function () {
                require(!dock.pinned, "Unrelated settings change reset the saved pin state");
                require(displays.views.length === views.length, "Unchanged display layout recreated views");
                for (let i = 0; i < views.length; ++i)
                    require(displays.views[i].item === views[i].item && displays.views[i].window === views[i].window, "Unchanged monitor view was destroyed");
                done(0);
            });
        });
    }
    function checkBarDialogMonitors() {
        require(displays.hostMonitorCount >= 2, "Multiple outputs required");
        rdp.setOption("useMultimon", "1");
        window.connectedView = true;
        displays.startFullscreen();
        function dialogs(owner, complete) {
            function show(name, next) {
                const dialog = find(name);
                dialog.open();
                after(350, function () {
                    const nativeWindow = dialog.contentItem.Window.window;
                    require(nativeWindow !== window, "Settings did not open in their own window");
                    require(nativeWindow.screen.name === owner.screen.name, "Settings opened on the wrong monitor");
                    require(nativeWindow.transientParent === owner, "Settings retained the wrong monitor window as parent");
                    dialog.close();
                    after(100, next);
                });
            }
            show("quickSettingsDialog", function () {
                show("connectionInformationDialog", complete);
            });
        }
        function monitor(index) {
            if (index === displays.views.length) {
                window.showNormal();
                after(500, function () { dialogs(window, function () { done(0); }); });
                return;
            }
            const target = displays.views[index], geometry = displayPlatform.screenGeometry(target.name);
            const source = displays.views[displays.barScreen].item;
            require(displays.moveBar(source, Qt.point(geometry.x + geometry.width / 2, geometry.y + 1), 0.5, 0, true), "Connection bar did not cross to the target monitor");
            displays.finishBarMove();
            after(200, function () { dialogs(target.window, function () { monitor(index + 1); }); });
        }
        after(900, function () { monitor(0); });
    }
    function checkMulti() {
        const folder = arg("--check-multi-monitor");
        io({
            op: "mkdir",
            path: folder
        });
        require(displays.hostMonitorCount >= 2, "Multiple outputs required");
        rdp.setOption("useMultimon", "1");
        rdp.setOption("computer", "very-long-hostname.multi-monitor.example.com");
        window.connectedView = true;
        displays.startFullscreen();
        after(900, function () {
            const plan = displayPlatform.plan(true);
            require(displays.fullscreen && displays.monitorCount === plan.monitors.length, "Fullscreen views differ from topology");
            for (let i = 0; i < displays.views.length; ++i) {
                const view = displays.views[i], m = plan.monitors[i], g = displayPlatform.screenGeometry(m.name);
                require(view.window.screen.name === m.name && view.window.visibility === Window.FullScreen && view.window.width === g.width && view.window.height === g.height, "Wrong output geometry");
                require(plan.monitors.length === 1 ? view.item.viewport.width === 0 && view.item.viewport.height === 0
                    : view.item.viewport.x === m.x - plan.bounds.x && view.item.viewport.y === m.y - plan.bounds.y && view.item.viewport.width === m.width && view.item.viewport.height === m.height, "Wrong framebuffer crop");
                require(view.item.barVisible === (view.window === window), "Primary bar placement wrong");
                require(displays.remoteResolutions[i].width === m.width && displays.remoteResolutions[i].height === m.height,
                    "Quick settings used combined or logical dimensions for a monitor");
                if (view.window !== window)
                    require((view.window.flags & Qt.Tool) === Qt.Tool && view.window.transientParent === window, "Ungrouped satellite");
                capture(view.window, folder + "/" + m.name + ".png");
            }
            const homeView = displays.views.find(view => view.window === window);
            const source = homeView.item, target = displays.views.find(view => view !== homeView), g = displayPlatform.screenGeometry(target.name), saved = rdp.connectionBarState;
            require(displays.moveBar(source, Qt.point(g.x + 1, g.y + g.height / 2), 0.5, 0, false), "Cross-output drag refused");
            require(source.barVisible && !source.barPaintVisible && target.item.barPaintVisible,
                "Cross-output drag painted the old bar before release");
            const home = displayPlatform.screenGeometry(homeView.name);
            require(displays.moveBar(source, Qt.point(home.x + 1, home.y + home.height / 2), 0.5, 0, false), "Return drag refused");
            require(source.barPaintVisible && !target.item.barPaintVisible, "Return drag retained the other bar");
            require(displays.moveBar(source, Qt.point(g.x + 1, g.y + g.height / 2), 0.5, 0, false), "Second crossing refused");
            displays.finishBarMove();
            after(200, function () {
                const dock = qtBridge.find(target.window, "connectionBarDock");
                require(!source.barVisible && target.item.barVisible && dock.sideEdge && !dock.pinned, "Cross-output side/pin state wrong");
                require(rdp.connectionBarState.edge === saved.edge && rdp.connectionBarState.offset === saved.offset, "Secondary position persisted");
                displays.minimize();
                after(400, function () {
                    for (const v of displays.views)
                        if (v.window !== window)
                            require(!v.window.visible, "Minimize left satellite visible");
                    displays.startFullscreen();
                    after(400, function () {
                        for (const v of displays.views)
                            require(v.window.visible, "Restore lost monitor");
                        window.showNormal();
                        after(500, function () {
                            require(!displays.fullscreen && displays.monitorCount === 0 && source.viewport.width === 0, "Restore retained stale monitor/crop");
                            require(source.width === window.width && source.height === window.height, "Restored remote view retained fullscreen dimensions");
                            done(0);
                        });
                    });
                });
            });
        });
    }
    function liveImages() {
        if (!io({
            op: "env",
            name: "FNRDP_IMAGE_TEST_EXTERNAL"
        })) {
            qtBridge.setClipboard({
                text: io({
                    op: "image-script"
                })
            });
            after(1000, function () {
                command('powershell -NoProfile -STA -Command "iex (Get-Clipboard -Raw)"');
            });
        }
        after(4500, function () {
            qtBridge.setClipboard({
                image: io({
                    op: "image-pattern"
                })
            });
        });
        until(function () {
            return qtBridge.clipboard.remote && qtBridge.clipboard.text === "FNRDP Paint image copied";
        }, function () {
            const clip = qtBridge.clipboard;
            require(clip.width === 160 && clip.height === 96 && clip.first === "#ff0000" && clip.last === "#00ff00", "Returned image pixels differ");
            capture(window, launch.output);
            done(0);
        }, 300);
    }
    function liveFiles() {
        fileFixture = io({
            op: "file-fixture",
            desktop: qtBridge.desktop,
            large: has("--exercise-files-large")
        });
        io({
            op: "write",
            path: launch.output + ".ps1",
            text: "\ufeff" + fileFixture.script
        });
        if (!io({
            op: "env",
            name: "FNRDP_FILE_TEST_EXTERNAL"
        }))
            qtBridge.setClipboard({
                text: fileFixture.script
            });
        const script = io({
            op: "env",
            name: "FNRDP_FILE_TEST_SCRIPT"
        });
        if (!io({
            op: "env",
            name: "FNRDP_FILE_TEST_EXTERNAL"
        }))
            after(1000, function () {
                command(script ? 'powershell -NoProfile -STA -ExecutionPolicy Bypass -File ' + script : 'powershell -NoProfile -STA -Command "iex (Get-Clipboard -Raw)"');
            });
        until(function () {
            return qtBridge.clipboard.remote && qtBridge.clipboard.text === "FNRDP_FILE_TEST_READY";
        }, function () {
            qtBridge.setClipboard({
                files: [qtBridge.desktop + "/" + fileFixture.name]
            });
            if (has("--rename-copied-source"))
                after(600, function () {
                    io({ op: "rename", path: qtBridge.desktop + "/" + fileFixture.name,
                        destination: qtBridge.desktop + "/" + fileFixture.name + ".moved" });
                });
            after(1500, function () {
                const s = find("remoteSurface");
                qtBridge.click(s);
                combo(Qt.Key_Control, 37, Qt.Key_V, 55, Qt.ControlModifier);
            });
        }, 900);
        until(function () {
            return qtBridge.clipboard.remote && qtBridge.clipboard.files.length > 0;
        }, function () {
            if (has("--exercise-files-large")) {
                window.showMinimized();
                io({
                    op: "start",
                    name: "dolphin",
                    args: ["--new-window", qtBridge.desktop]
                });
                after(2500, function () {
                    io({
                        op: "start",
                        name: "ydotool",
                        args: ["key", "29:1", "47:1", "47:0", "29:0"]
                    });
                });
                after(3500, function () {
                    io({
                        op: "start",
                        name: "spectacle",
                        args: ["-b", "-n", "-f", "-p", "-o", launch.output + ".progress.png"]
                    });
                });
            } else {
                io({
                    op: "copy",
                    source: qtBridge.clipboard.files[0],
                    destination: "file:" + qtBridge.desktop + "/"
                });
            }
            until(function () {
                const r = qtBridge.io({
                    op: "hash",
                    path: qtBridge.desktop + "/" + fileFixture.incoming,
                    size: fileFixture.size
                });
                return r.value === fileFixture.expected;
            }, function () {
                window.showFullScreen();
                after(1500, function () {
                    require(qtBridge.drop(find("remoteSurface"), qtBridge.desktop + "/" + fileFixture.drop), "Host-to-Windows drop refused");
                    until(function () {
                        require(!qtBridge.clipboard.text.startsWith("FNRDP_FILES_CHECK_FAILED:"), qtBridge.clipboard.text);
                        return qtBridge.clipboard.text === "FNRDP_FILES_CHECK_PASS";
                    }, function () {
                        capture(window, launch.output);
                        done(0);
                    }, 1200);
                });
            }, 1200);
        }, 900);
    }
    function liveQuick() {
        const out = launch.output;
        io({
            op: "mkdir",
            path: out
        });
        const dialog = find("quickSettingsDialog"), tabs = find("quickSettingsTabs");
        require(rdp.sessionCapabilities.displayControl && rdp.sessionCapabilities.clipboard, "Channels not negotiated");
        const dock = find("connectionBarDock");
        require(dock.preferredWidth === 0 && Math.abs(dock.barLength - dock.minimumLength) < 1, "Default bar size incorrect");
        capture(window, out + "/session.png");
        window.showNormal();
        window.width = 1200;
        window.height = 800;
        until(function () {
            return !displays.fullscreen && rdp.remoteWidth === Math.round(window.width * displayPlatform.pixelRatio(window));
        }, function () {
            dialog.open();
            tabs.currentIndex = 0;
            after(400, function () {
                click("quickAutoResize");
                find("quickResolutionWidth").text = "1024";
                find("quickResolutionHeight").text = "768";
                click("quickApplyResolution");
                until(function () {
                    return rdp.remoteWidth === 1024 && rdp.remoteHeight === 768;
                }, function () {
                    capture(dialog, out + "/display.png");
                    window.width = 1280;
                    window.height = 760;
                    after(1100, function () {
                        require(rdp.remoteWidth === 1024 && rdp.remoteHeight === 768, "Fixed resolution changed on resize");
                        click("quickAutoResize");
                        tabs.currentIndex = 1;
                        after(300, function () {
                            if (rdp.config.clipboard === "0")
                                click("quickClipboard");
                            capture(dialog, out + "/resources.png");
                            click("quickClipboard");
                            require(rdp.config.clipboard === "0" && !rdp.reconnectRequired, "Clipboard toggle required reconnect");
                            click("quickClipboard");
                            click("quickPrinters");
                            require(rdp.reconnectRequired, "Printer negotiation missing");
                            capture(dialog, out + "/resources-pending.png");
                            click("quickPrinters");
                            require(!rdp.reconnectRequired, "Reverted printer remained pending");
                            const resources = find("quickResourcesScrollView").contentItem;
                            resources.contentY = Math.max(0, Math.min(resources.contentHeight - resources.height,
                                find("quickCameraSharing").mapToItem(resources.contentItem, 0, 0).y - 40));
                            click("quickCameraSharing");
                            require(rdp.reconnectRequired, "Camera negotiation missing");
                            capture(dialog, out + "/camera-pending.png");
                            click("quickCameraSharing");
                            require(!rdp.reconnectRequired, "Reverted camera remained pending");
                            resources.contentY = 0;
                            tabs.currentIndex = 2;
                            after(300, function () {
                                capture(dialog, out + "/experience.png");
                                click("quickWallpaper");
                                require(rdp.reconnectRequired, "Appearance negotiation missing");
                                capture(dialog, out + "/experience-pending.png");
                                dialog.close();
                                window.reconnectWithSettings();
                                until(function () {
                                    require(!find("credentialsDialog").opened, "Session restart asked for a password");
                                    require(!find("masterPasswordDialog").opened, "Session restart asked to unlock passwords");
                                    return rdp.state === "connected" && !rdp.reconnectRequired;
                                }, function () {
                                    rdp.setOption("disableWallpaper", "0");
                                    dialog.open();
                                    tabs.currentIndex = 2;
                                    after(400, function () {
                                        capture(dialog, out + "/reconnected.png");
                                        done(0);
                                    });
                                }, 300);
                            });
                        });
                    });
                });
            });
        });
    }
}
