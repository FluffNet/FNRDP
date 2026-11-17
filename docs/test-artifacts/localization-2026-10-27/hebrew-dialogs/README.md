# Hebrew dialogs and history - 2026-10-27

The expanded computer-history popup exposed a missing mirroring boundary in its
separate window. It now inherits RTL explicitly, puts remove buttons on the
right and the scrollbar on the left, and keeps host identifiers in readable
left-to-right order. Its addresses are sample entries in an isolated profile.
Opening, closing and deleting a sample entry were checked; seven of eight
entries remained after deletion.

The password-field padding used an unavailable `mirrored` property. It now uses
the application direction explicitly. Password masking, reveal/hide and popup
selection/toggle/Escape checks passed in Hebrew, English, German and Japanese,
with console logging enabled and no QML reference/type errors.

All three Quick Settings tabs and Connection Information were captured during a
real RDP connection to dev-vm. Client credentials and the host sign-in/error
state use the same installed UI components in isolated render fixtures. The NLA
password dialog capture comes from the final full-language module audit.
No real password is shown. No normal user history or saved account was edited.

The follow-up package was installed on dev-vm and shy-pc. All 129 payload files
match on both machines; host services are active and TLS hosting is preserved.
The normal shy-pc FNRDP window was restarted as PID 251501. Package version remains
2026.11-2. The test VM remains skipped at the user's request.

- [Computer history](computer-history.png)
- Quick Settings: [Display](quick-display.png), [Resources](quick-resources.png), [Experience](quick-experience.png)
- [Connection Information](connection-information.png)
- [Client sign-in](client-sign-in.png)
- [Host sign-in/error state](host-sign-in.png)
- [NLA password dialog](nla-password.png)
