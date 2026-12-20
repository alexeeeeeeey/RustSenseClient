// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

#include <QDateTime>
#include <QSaveFile>
#include <QSysInfo>

void Window::exportDiagnostics()
{
    const auto path = QFileDialog::getSaveFileName(this, "Export diagnostics",
                                                   "RustSense-diagnostics.json", "JSON (*.json)");
    if (path.isEmpty())
        return;

    const auto state = call(backend.get(), {{"op", "state"}}).value("value").toObject();
    const auto controller = state.value("controller").toObject();
    const auto forza = forzaPage->snapshot();
    QJsonObject report{
        {"utc", QDateTime::currentDateTimeUtc().toString(Qt::ISODate)},
        {"os", QSysInfo::prettyProductName()},
        {"architecture", QSysInfo::currentCpuArchitecture()},
        {"qt", QString::fromLatin1(qVersion())},
        {"connected", connected},
        {"controller_error", !controller.value("error").toString().isEmpty()},
        {"virtual_model", runningModel},
        {"running", state.value("running")},
        {"attached", state.value("attached")},
        {"forwarding", forwardingSettings()},
        {"profile_load_error", !profileLoadError.isEmpty()},
        {"forza_listen", forza.value("listen")},
        {"forza_port", forza.value("network").toObject().value("udp_port")},
        {"forza_receiving", controller.value("forza").toBool()},
    };
    if (connected)
        report.insert("transport", activeDevice.value("bluetooth").toBool() ? "Bluetooth" : "USB");
#ifdef Q_OS_WIN
    report.insert("hidhide_available", !hidhide::executable().isEmpty());
    report.insert("hidhide_registered", hidHideRegistered);
    report.insert("automatic_hide", hidHideApplied);
    report.insert("restore_pending", !automaticallyHiddenDevice.isEmpty() && !hidHideApplied);
#endif
    QSaveFile file(path);
    const auto bytes = QJsonDocument(report).toJson();
    if (!file.open(QIODevice::WriteOnly) || file.write(bytes) != bytes.size() || !file.commit()) {
        showMessage(file.errorString());
        return;
    }
    showMessage("Diagnostics saved");
}
