// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QDir>
#include <QFile>
#include <QProcess>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <qt_windows.h>

namespace hidhide {

enum class CommandStatus { Success, Busy, Failed };

struct CommandResult {
    CommandStatus status;
    QString text;
};

enum class Visibility { Visible, Hidden, AppSpecific, Unknown };

inline bool listed(const QString &snapshot, const QString &device)
{
    const auto rule = QString("--dev-hide \"%1\"").arg(device);
    for (const auto &line : snapshot.split('\n')) {
        if (line.trimmed().compare(rule, Qt::CaseInsensitive) == 0)
            return true;
    }
    return false;
}

inline Visibility visibility(const QString &snapshot, const QString &device)
{
    const auto lines = snapshot.split('\n');
    bool cloaking = false;
    bool cloakKnown = false;
    bool inverse = false;
    bool modeKnown = false;
    for (const auto &line : lines) {
        const auto command = line.trimmed();
        if (command == "--cloak-on" || command == "--cloak-off") {
            cloakKnown = true;
            cloaking = command == "--cloak-on";
        } else if (command == "--inv-on" || command == "--inv-off") {
            modeKnown = true;
            inverse = command == "--inv-on";
        }
    }
    if (!cloakKnown || device.isEmpty())
        return Visibility::Unknown;
    if (!cloaking || !listed(snapshot, device))
        return Visibility::Visible;
    if (!modeKnown)
        return Visibility::Unknown;
    return inverse ? Visibility::AppSpecific : Visibility::Hidden;
}

inline QString executable()
{
    const QString installDir = "Nefarius Software Solutions/HidHide";
    for (const auto *variable : {"ProgramFiles", "ProgramFiles(x86)"}) {
        const auto root = qEnvironmentVariable(variable);
        if (root.isEmpty())
            continue;
        const QDir dir(QDir(root).filePath(installDir));
        for (const auto *name : {"HidHideCLI.exe", "x64/HidHideCLI.exe"}) {
            if (dir.exists(name))
                return dir.filePath(name);
        }
    }
    return QStandardPaths::findExecutable("HidHideCLI.exe");
}

inline CommandResult run(const QString &tool, const QStringList &args)
{
    QTemporaryDir files;
    if (!files.isValid())
        return {CommandStatus::Failed, files.errorString()};

    const auto stdoutPath = files.filePath("stdout");
    const auto stderrPath = files.filePath("stderr");
    QProcess process;
    process.setStandardInputFile(QProcess::nullDevice());
    process.setStandardOutputFile(stdoutPath);
    process.setStandardErrorFile(stderrPath);
    // HidHideCLI needs a console even with redirected output.
    process.setCreateProcessArgumentsModifier([](QProcess::CreateProcessArguments *arguments) {
        arguments->flags &= ~DWORD(CREATE_NO_WINDOW);
        arguments->flags |= CREATE_NEW_CONSOLE;
        arguments->startupInfo->dwFlags |= STARTF_USESHOWWINDOW;
        arguments->startupInfo->wShowWindow = SW_HIDE;
    });
    process.start(tool, args);
    if (!process.waitForStarted(1500))
        return {CommandStatus::Failed, process.errorString()};
    if (process.state() != QProcess::NotRunning && !process.waitForFinished(3000)
        && process.state() != QProcess::NotRunning) {
        const auto error = process.errorString();
        process.kill();
        process.waitForFinished(1000);
        return {CommandStatus::Failed, error};
    }

    const auto read = [](const QString &path) {
        QFile file(path);
        if (!file.open(QIODevice::ReadOnly))
            return QString{};
        return QString::fromLocal8Bit(file.readAll()).trimmed();
    };
    const auto output = read(stdoutPath);
    const auto error = read(stderrPath);
    if (process.exitCode() == 0 && process.exitStatus() == QProcess::NormalExit && error.isEmpty())
        return {CommandStatus::Success, output};

    const auto diagnostics = error.isEmpty() ? output : error;
    if (diagnostics.contains("0x0005", Qt::CaseInsensitive)
        || diagnostics.contains("0x0020", Qt::CaseInsensitive))
        return {CommandStatus::Busy, diagnostics};
    if (diagnostics.isEmpty())
        return {CommandStatus::Failed, QString("HidHideCLI exit code %1").arg(process.exitCode())};
    return {CommandStatus::Failed, diagnostics};
}

} // namespace hidhide
