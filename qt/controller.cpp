// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

#ifdef Q_OS_WIN
static QString findTool(const QString &name, const QString &relative)
{
    for (const auto &variable : {"ProgramFiles", "ProgramFiles(x86)"}) {
        const auto root = qEnvironmentVariable(variable);
        if (root.isEmpty())
            continue;
        const auto path = QDir(root).filePath(relative + "/" + name);
        if (QFileInfo::exists(path))
            return path;
    }
    return QStandardPaths::findExecutable(name);
}
#endif

void Window::discoverController()
{
    scan();
    if (!connected && !manualDisconnect)
        connectSelected();
}

void Window::connectSelected()
{
    const auto device = devices->currentData().toJsonObject();
    if (device.isEmpty() || !run({{"op", "open"}, {"path", device.value("path")}}))
        return;
    connected = true;
    hideOnAttach = true;
    activeDevice = device;
    lastError.clear();
    updateControls();
#ifdef Q_OS_WIN
    refreshPhysicalInput();
#endif
    applyOutput();
    updateForwarding();
    startVirtual();
    forzaPage->controllerConnected();
}

void Window::scan()
{
    QJsonValue data;
    if (!run({{"op", "scan"}}, &data))
        return;
    const auto old = devices->currentData().toJsonObject().value("path");
    const QSignalBlocker blocker(devices);
    devices->clear();
    for (const auto &item : data.toArray()) {
        const auto device = item.toObject();
        const auto name = device.value("name").toString();
        const auto link = device.value("bluetooth").toBool() ? "Bluetooth" : "USB";
        const auto serial = device.value("serial").toString();
        const auto suffix = serial.isEmpty() ? QString{} : " · " + serial;
        devices->addItem(name + " · " + link + suffix, device);
        if (device.value("path") == old)
            devices->setCurrentIndex(devices->count() - 1);
    }
    if (devices->count() == 0)
        devices->addItem("No DualSense controllers found");
    updateControls();
}

void Window::updateState()
{
    const auto state = call(backend.get(), {{"op", "state"}}).value("value").toObject();
    const auto controller = state.value("controller").toObject();
    const auto error = controller.value("error").toString();
    if (!error.isEmpty() && error != lastError)
        showMessage(error);
    lastError = error;
    if (connected && controller.value("disconnected").toBool()) {
        disconnectController();
        showMessage("Controller disconnected. " + error);
        return;
    }
    setVirtualAttached(state.value("attached").toBool());
#ifdef Q_OS_LINUX
    if (connected)
        setPhysicalInputStatus(state.value("physical_hidden").toBool() ? "Hidden" : "Visible");
#endif
    forzaPage->updateStatus(connected, controller.value("forza"));
    const auto input = controller.value("input").toObject();
    updateTray(input.value("battery"));
    const auto data = input.value("axes").toArray();
    const bool live = data.size() == 6;
    for (int index = 0; index < 2; ++index) {
        const int x = live ? data.at(index * 2).toInt() : 128;
        const int y = live ? data.at(index * 2 + 1).toInt() : 128;
        plots[index]->setPosition(x, y, live);
        values[index]->setText(live ? QString("X %1   Y %2").arg(x).arg(y) : QString("X --   Y --"));
        if (live)
            triggerMeters[index]->setValue(data.at(index + 4).toInt());
        else
            triggerMeters[index]->reset();
    }
    QStringList pressed;
    const auto bits = input.value("buttons").toArray();
    if (bits.size() == 3) {
        const QStringList names{"Square", "Cross", "Circle", "Triangle",
                                "L1", "R1", "L2", "R2", "Create", "Options", "L3", "R3",
                                "PS", "Touchpad", "Mute"};
        const int face = bits.at(0).toInt();
        const int word = (face >> 4) | (bits.at(1).toInt() << 4) | (bits.at(2).toInt() << 12);
        for (qsizetype i = 0; i < names.size(); ++i) {
            if ((word & (1 << i)) != 0)
                pressed.append(names[i]);
        }
        const QStringList directions{"↑", "↗", "→", "↘", "↓", "↙", "←", "↖"};
        if ((face & 15) < directions.size())
            pressed.append(directions.at(face & 15));
    }
    buttons->setText(pressed.isEmpty() ? QString("No buttons pressed") : pressed.join(", "));
    for (int row = 0; row < 2; ++row) {
        const auto axes = input.value(row == 0 ? "gyro" : "accel").toArray();
        for (int axis = 0; axis < 3; ++axis) {
            motionValues[row * 3 + axis]->setText(
                axes.size() == 3 ? QString::number(axes.at(axis).toInt()) : QString("--"));
        }
    }
    QStringList contacts;
    for (const auto &point : input.value("touch").toArray()) {
        const auto coordinates = point.toArray();
        if (coordinates.size() == 2)
            contacts.append(QString("(%1, %2)").arg(coordinates.at(0).toInt()).arg(coordinates.at(1).toInt()));
    }
    touch->setText(contacts.isEmpty() ? QString("No touch contacts") : contacts.join(" / "));
    if (connected) {
        const auto battery = input.value("battery");
        const auto transport = activeDevice.value("bluetooth").toBool() ? "Bluetooth" : "USB";
        connectionStatus->setText(battery.isDouble()
                                      ? QString("%1 / %2%").arg(transport).arg(battery.toInt())
                                      : QString(transport));
        details->setText(live ? "Receiving controller input" : "Waiting for controller input");
    }
}

void Window::updateControls()
{
    connectButton->setText(connected ? "Disconnect" : "Connect");
    connectButton->setEnabled(connected || !devices->currentData().isNull());
    devices->setEnabled(!connected);
    if (!connected) {
        connectionStatus->setText("Disconnected");
        setPhysicalInputStatus("No controller connected");
    }
    rumbleButton->setEnabled(connected);
    hapticsButton->setEnabled(connected && activeDevice.value("bluetooth").toBool());
    hapticsButton->setToolTip(activeDevice.value("bluetooth").toBool()
                                 ? QString("Play a PCM pulse on each actuator")
                                 : QString("PCM haptics test requires Bluetooth"));
    const auto model = virtualModel->currentData().toString();
    const bool dualSense = model == "ds";
    const bool bluetooth = connected && activeDevice.value("bluetooth").toBool();
    for (std::size_t index = 0; index < feedbackOptions.size(); ++index) {
        auto *option = forwardingOptions[index];
        switch (feedbackOptions[index].support) {
        case FeedbackSupport::All: option->setEnabled(true); break;
        case FeedbackSupport::SonyLightbar: option->setEnabled(dualSense || model == "ds4"); break;
        case FeedbackSupport::DualSense: option->setEnabled(dualSense); break;
        case FeedbackSupport::BluetoothAudio: option->setEnabled(dualSense && bluetooth); break;
        }
    }
    virtualButton->setEnabled(connected && attach.state() == QProcess::NotRunning);
    virtualButton->setText(running ? "Stop emulation" : "Start emulation");
    hide->setEnabled(connected);
    unhide->setEnabled(connected);
    updateVirtualStatus();
}

void Window::updateVirtualStatus()
{
    if (attached)
        virtualStatus->setText("Attached to the OS");
    else if (running)
        virtualStatus->setText(QString("Listening on 127.0.0.1:%1").arg(usbIpPort));
    else
        virtualStatus->setText("Stopped");
}

void Window::setPhysicalInputStatus(const QString &text)
{
    if (physicalInputStatus->text() != text)
        physicalInputStatus->setText(text);
}

void Window::setVirtualAttached(bool ready)
{
    if (attached == ready)
        return;
    attached = ready;
    updateVirtualStatus();
    if (ready) {
        if (hideOnAttach)
            hideAfterAttach();
#ifdef Q_OS_WIN
        refreshPhysicalInput();
#endif
        return;
    }
    releaseAutomaticHide();
#ifdef Q_OS_WIN
    refreshPhysicalInput();
#endif
}

void Window::applyVirtualModel()
{
    if (running && virtualModel->currentData().toString() != runningModel) {
        if (stopVirtual()) {
            startVirtual();
        } else {
            const QSignalBlocker blocker(virtualModel);
            virtualModel->setCurrentIndex(virtualModel->findData(runningModel));
        }
    }
    updateControls();
}

void Window::startVirtual()
{
    if (!connected || running || attach.state() != QProcess::NotRunning)
        return;
    QJsonValue result;
    const auto model = virtualModel->currentData().toString();
    if (!run({{"op", "start"}, {"persona", model}}, &result))
        return;
    const auto address = result.toObject();
    usbIpPort = QString::number(address.value("port").toInt());
    usbIpBus = address.value("bus").toString();
    running = true;
    runningModel = model;
    updateControls();
#ifdef Q_OS_WIN
    auto tool = findTool("usbip.exe", "USBip");
    if (tool.isEmpty())
        tool = findTool("usbip.exe", "usbip-win2");
    if (tool.isEmpty()) {
        showMessage("Install usbip-win2 to attach the virtual controller on Windows.");
        return;
    }
    attach.start(tool, {"--tcp-port", usbIpPort, "attach", "-r", "127.0.0.1", "-b", usbIpBus});
#else
    const auto tool = QStandardPaths::findExecutable("pkexec");
    if (tool.isEmpty()) {
        showMessage("Run sudo \"" + QCoreApplication::applicationFilePath() + "\" --attach-linux " + usbIpPort, 12000);
        return;
    }
    attach.start(tool, {QCoreApplication::applicationFilePath(), "--attach-linux", usbIpPort});
#endif
}

bool Window::stopVirtual()
{
    if (attach.state() != QProcess::NotRunning) {
        const QSignalBlocker blocker(&attach);
        attach.kill();
        if (!attach.waitForFinished(1000) && attach.state() != QProcess::NotRunning) {
            showMessage("Could not stop the USB/IP attach process");
            return false;
        }
    }
    if (!run({{"op", "stop"}}))
        return false;
    running = false;
    runningModel.clear();
    setVirtualAttached(false);
    updateControls();
    return true;
}

void Window::disconnectController()
{
    rumbleStop.stop();
    if (!stopVirtual())
        setVirtualAttached(false);
    run({{"op", "close"}});
    connected = false;
    details->setText("Select a DualSense controller");
    scan();
    updateControls();
}
