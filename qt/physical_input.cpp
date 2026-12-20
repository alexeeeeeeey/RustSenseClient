// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

#ifdef Q_OS_WIN
void Window::refreshPhysicalInput()
{
    if (!connected || !physicalInputStatus->isVisible())
        return;

    const auto tool = hidhide::executable();
    if (tool.isEmpty()) {
        setPhysicalInputStatus("Unknown, HidHide unavailable");
        return;
    }
    const auto device = call(backend.get(), {{"op", "physical-id"}}).value("value").toString();
    if (device.isEmpty()) {
        setPhysicalInputStatus("Unknown");
        return;
    }
    const auto result = hidhide::run(tool, {"--cloak-state", "--inv-state", "--dev-list"});
    if (result.status != hidhide::CommandStatus::Success) {
        setPhysicalInputStatus(result.status == hidhide::CommandStatus::Busy ? "Unknown, HidHide busy" : "Unknown");
        return;
    }
    switch (hidhide::visibility(result.text, device)) {
    case hidhide::Visibility::Visible: setPhysicalInputStatus("Visible"); break;
    case hidhide::Visibility::Hidden: setPhysicalInputStatus("Hidden"); break;
    case hidhide::Visibility::AppSpecific: setPhysicalInputStatus("Depends on the app"); break;
    case hidhide::Visibility::Unknown: setPhysicalInputStatus("Unknown"); break;
    }
}

bool Window::hidHideCommand(const QStringList &args, QString *output)
{
    const auto tool = hidhide::executable();
    if (tool.isEmpty()) {
        showMessage("Install HidHide to hide physical input.");
        return false;
    }
    const auto result = hidhide::run(tool, args);
    switch (result.status) {
    case hidhide::CommandStatus::Success:
        if (output)
            *output = result.text;
        return true;
    case hidhide::CommandStatus::Busy:
        showMessage("HidHide is busy. Close HidHide Configuration Client to continue.", 10000);
        hidHideRetry.start();
        return false;
    case hidhide::CommandStatus::Failed:
        showMessage(result.text);
        return false;
    }
    return false;
}

bool Window::registerHidHide(const QString &instance)
{
    QString state;
    if (!hidHideCommand({"--inv-state"}, &state))
        return false;
    if (!state.contains("--inv-off")) {
        showMessage("Switch HidHide to its regular application allowlist mode.");
        return false;
    }
    QStringList args{"--app-reg", QDir::toNativeSeparators(QCoreApplication::applicationFilePath())};
    if (!instance.isEmpty())
        args << "--dev-hide" << instance << "--cloak-on";
    hidHideRegistered = hidHideCommand(args);
    return hidHideRegistered;
}

bool Window::rememberAutomaticHide(const QString &device)
{
    QSettings settings;
    if (device.isEmpty())
        settings.remove("hidhide/automaticDevice");
    else
        settings.setValue("hidhide/automaticDevice", device);
    settings.sync();
    if (settings.status() != QSettings::NoError) {
        showMessage("Could not save HidHide recovery state");
        return false;
    }
    automaticallyHiddenDevice = device;
    return true;
}

void Window::syncHidHide()
{
    if (!hideLock.isLocked()) {
        hideLock.setStaleLockTime(0);
        if (!hideLock.tryLock()) {
            showMessage("HidHide control unavailable in this instance");
            return;
        }
        automaticallyHiddenDevice = QSettings().value("hidhide/automaticDevice").toString();
    }
    if (!hidHideApplied)
        releaseAutomaticHide();
    if (!hidhide::executable().isEmpty() && (hidHideRegistered || registerHidHide())
        && attached && hideOnAttach)
        hideAfterAttach();
    refreshPhysicalInput();
}
#endif
void Window::setManualVisibility(bool hidden)
{
#ifdef Q_OS_WIN
    if (!hideLock.isLocked() || (!hidHideApplied && !automaticallyHiddenDevice.isEmpty())) {
        syncHidHide();
        if (!hideLock.isLocked() || (!hidHideApplied && !automaticallyHiddenDevice.isEmpty()))
            return;
    }
#endif
    const bool changed = setHidden(hidden);
#ifdef Q_OS_WIN
    refreshPhysicalInput();
#endif
    if (!changed)
        return;
    hideOnAttach = false;
#ifdef Q_OS_WIN
    hidHideApplied = false;
    rememberAutomaticHide({});
#else
    automaticallyGrabbed = false;
#endif
}

void Window::hideAfterAttach()
{
#ifdef Q_OS_WIN
    if (!hideLock.isLocked() || hidhide::executable().isEmpty() || hidHideApplied || !automaticallyHiddenDevice.isEmpty())
        return;
    QJsonValue value;
    QString devices;
    if (!run({{"op", "hide"}, {"enabled", true}}, &value)
        || !hidHideCommand({"--dev-list"}, &devices))
        return;
    const auto instance = value.toString();
    // Persist ownership before the CLI can change the driver, including partial failures.
    if (!hidhide::listed(devices, instance) && !rememberAutomaticHide(instance))
        return;
    if (!registerHidHide(instance)) {
        releaseAutomaticHide();
        return;
    }
    hidHideApplied = true;
    showMessage("Physical input hidden");
#else
    automaticallyGrabbed = setHidden(true);
#endif
}

void Window::releaseAutomaticHide()
{
#ifdef Q_OS_WIN
    hidHideApplied = false;
    if (automaticallyHiddenDevice.isEmpty())
        return;
    if (hidhide::executable().isEmpty()) {
        showMessage("Install HidHide to restore physical input");
        return;
    }
    QString devices;
    if (!hidHideCommand({"--dev-list"}, &devices)
        || (hidhide::listed(devices, automaticallyHiddenDevice)
            && !hidHideCommand({"--dev-unhide", automaticallyHiddenDevice}))
        || !rememberAutomaticHide({}))
        hidHideRetry.start();
#else
    if (automaticallyGrabbed && setHidden(false))
        automaticallyGrabbed = false;
#endif
}

bool Window::setHidden(bool enabled)
{
    QJsonValue value;
    if (!run({{"op", "hide"}, {"enabled", enabled}}, &value))
        return false;
#ifdef Q_OS_WIN
    const auto instance = value.toString();
    if (enabled ? !registerHidHide(instance) : !hidHideCommand({"--dev-unhide", instance}))
        return false;
#endif
    showMessage(enabled ? "Physical input hidden" : "Physical input restored");
    return true;
}
