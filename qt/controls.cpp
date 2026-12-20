// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

void Window::buildInput(QStackedWidget *pages)
{
    auto *page = new QWidget;
    auto *layout = new QVBoxLayout(page);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(14);
    auto *sticks = new QHBoxLayout;
    sticks->setSpacing(14);
    for (int index = 0; index < 2; ++index) {
        auto *panel = dashboard::card(index == 0 ? "Left stick" : "Right stick");
        plots[index] = new dashboard::StickPlot;
        values[index] = dashboard::label("X --   Y --", "numeric");
        values[index]->setAlignment(Qt::AlignHCenter);
        panel->addWidget(plots[index], 1);
        panel->addWidget(values[index]);
        sticks->addWidget(panel->parentWidget(), 1);
    }
    layout->addLayout(sticks, 1);

    auto *activityRow = new QHBoxLayout;
    activityRow->setSpacing(14);
    auto *triggers = dashboard::card("Triggers");
    for (int index = 0; index < 2; ++index) {
        auto *row = new QHBoxLayout;
        auto *name = dashboard::label(index == 0 ? "L2" : "R2", "muted");
        triggerMeters[index] = new QProgressBar;
        triggerMeters[index]->setAccessibleName(name->text());
        triggerMeters[index]->setRange(0, 255);
        triggerMeters[index]->setFormat("%v");
        row->addWidget(name);
        row->addWidget(triggerMeters[index], 1);
        triggers->addLayout(row);
    }
    triggers->addStretch();
    activityRow->addWidget(triggers->parentWidget(), 1);

    auto *activity = dashboard::card("Buttons, motion & touch");
    buttons = dashboard::label("No buttons pressed", "muted");
    touch = dashboard::label("No touch contacts", "muted");
    buttons->setWordWrap(true);
    activity->addWidget(buttons);
    auto *motion = new QGridLayout;
    motion->setHorizontalSpacing(4);
    motion->setVerticalSpacing(2);
    motion->setColumnStretch(4, 1);
    for (int row = 0; row < 2; ++row) {
        motion->addWidget(dashboard::label(row == 0 ? "Gyro" : "Accel", "muted"), row, 0);
        for (int axis = 0; axis < 3; ++axis) {
            auto *value = dashboard::label("--", "numeric");
            value->setAlignment(Qt::AlignRight | Qt::AlignVCenter);
            value->setFixedWidth(56);
            motionValues[row * 3 + axis] = value;
            motion->addWidget(value, row, axis + 1);
        }
    }
    activity->addLayout(motion);
    activity->addWidget(touch);
    activityRow->addWidget(activity->parentWidget(), 2);
    layout->addLayout(activityRow);
    pages->addWidget(page);
}

void Window::buildLighting(QVBoxLayout *lighting)
{
    auto *colorHeading = new QHBoxLayout;
    colorHeading->addWidget(dashboard::label("Lightbar", "muted"), 1);
    colorValue = new QLineEdit;
    colorValue->setFixedWidth(104);
    colorValue->setMaxLength(7);
    colorValue->setAccessibleName("Lightbar RGB hex code");
    colorHeading->addWidget(colorValue);
    lighting->addLayout(colorHeading);
    palette = new LightbarPalette;
    lighting->addWidget(palette);
    palette->commit = [this](const QColor &picked) {
        color = picked;
        colorValue->setText(color.name().toUpper());
        applyOutput();
    };
    connect(colorValue, &QLineEdit::editingFinished, this, [this] {
        QString text = colorValue->text().trimmed();
        if (!text.startsWith('#'))
            text.prepend('#');
        const QColor picked(text);
        if (text.size() == 7 && picked.isValid() && picked != color) {
            color = picked;
            selectLightbarColor();
            applyOutput();
        } else {
            colorValue->setText(color.name().toUpper());
        }
    });

    lighting->addSpacing(8);
    lighting->addWidget(dashboard::label("Player LED", "muted"));
    playerPatterns = new QButtonGroup(this);
    playerPatterns->setExclusive(false);
    auto *ledRow = new QHBoxLayout;
    ledRow->setSpacing(8);
    for (int index = 0; index < int(playerMasks.size()); ++index) {
        const int mask = playerMasks[index];
        QPixmap pattern(36, 8);
        pattern.fill(Qt::transparent);
        {
            QPainter paint(&pattern);
            paint.setRenderHint(QPainter::Antialiasing);
            paint.setPen(Qt::NoPen);
            for (int dot = 0; dot < 5; ++dot) {
                paint.setBrush(QColor(mask & (1 << dot) ? "#ededf0" : "#656570"));
                paint.drawEllipse(QPointF(4 + dot * 7, 4), 2.1, 2.1);
            }
        }
        auto *led = new DashboardButton(QIcon(pattern), QString::number(index + 1));
        led->setProperty("role", "led");
        led->setCheckable(true);
        led->setIconSize(pattern.size());
        led->setAccessibleName(QString("Player %1").arg(index + 1));
        playerPatterns->addButton(led, mask);
        ledRow->addWidget(led, 1);
    }
    lighting->addLayout(ledRow);
    connect(playerPatterns, &QButtonGroup::idClicked, this, [this](int mask) {
        for (auto *option : playerPatterns->buttons()) {
            if (playerPatterns->id(option) != mask)
                option->setChecked(false);
        }
        applyOutput();
    });
}

void Window::buildOutput(QStackedWidget *pages)
{
    auto *outputPage = new QWidget;
    auto *outer = new QVBoxLayout(outputPage);
    outer->setContentsMargins(0, 0, 0, 0);
    outer->setSpacing(14);
    auto *columns = new QHBoxLayout;
    columns->setSpacing(14);
    auto *lighting = dashboard::card("Lightbar & player LEDs");
    buildLighting(lighting);
    lighting->addStretch();
    columns->addWidget(lighting->parentWidget(), 1);

    auto *effects = dashboard::card("Controller effects");
    auto *form = new QFormLayout;
    form->setVerticalSpacing(12);
    mute = new DashboardCombo;
    mute->addItems({"Off", "On", "Pulse"});
    l2 = new QSpinBox;
    r2 = new QSpinBox;
    l2->setRange(0, 8);
    r2->setRange(0, 8);
    rumbleButton = new DashboardButton("Test rumble");
    hapticsButton = new DashboardButton("Test haptics");
    hapticsButton->setToolTip("Play a PCM pulse on each actuator over Bluetooth");
    l2->setButtonSymbols(QAbstractSpinBox::NoButtons);
    r2->setButtonSymbols(QAbstractSpinBox::NoButtons);
    form->addRow("Microphone LED", mute);
    form->addRow("L2 resistance", l2);
    form->addRow("R2 resistance", r2);
    effects->addLayout(form);
    auto *effectActions = new QHBoxLayout;
    effectActions->addWidget(rumbleButton);
    effectActions->addWidget(hapticsButton);
    effectActions->addStretch();
    effects->addLayout(effectActions);
    effects->addStretch();
    columns->addWidget(effects->parentWidget(), 1);
    outer->addLayout(columns, 1);

    pages->addWidget(outputPage);

    connect(mute, &QComboBox::currentIndexChanged, this, [this] { applyOutput(); });
    connect(l2, &QSpinBox::valueChanged, this, [this] { applyOutput(); });
    connect(r2, &QSpinBox::valueChanged, this, [this] { applyOutput(); });
    connect(hapticsButton, &QPushButton::clicked, this, [this] {
        rumbleStop.stop();
        if (run({{"op", "test-haptics"}}))
            showMessage("Playing left and right haptic pulses", 1500);
    });
    connect(rumbleButton, &QPushButton::clicked, this, [this] {
        if (run({{"op", "rumble"}, {"strength", 120}}))
            rumbleStop.start(400);
    });
}

void Window::buildVirtual(QStackedWidget *pages)
{
    auto *scroll = new QScrollArea;
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    auto *page = new QWidget;
    auto *layout = new QHBoxLayout(page);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(16);
    auto *emulation = dashboard::card("USB/IP emulation");
    virtualStatus = dashboard::label({}, "muted");
    virtualStatus->setWordWrap(true);
    virtualButton = new DashboardButton("Start emulation");
    virtualButton->setProperty("role", "primary");
    virtualModel = new DashboardCombo;
    virtualModel->setAccessibleName("Virtual controller model");
    virtualModel->addItem("Xbox 360", "xbox");
    virtualModel->addItem("DualShock 4", "ds4");
    virtualModel->addItem("DualSense", "ds");
    virtualModel->setCurrentIndex(virtualModel->findData("ds"));
    emulation->addWidget(virtualStatus);
    emulation->addWidget(virtualModel);
    emulation->addWidget(virtualButton);

    auto *isolation = dashboard::card("Physical input");
    physicalInputStatus = dashboard::label("No controller connected", "muted");
    physicalInputStatus->setWordWrap(true);
    isolation->addWidget(physicalInputStatus);
    hide = new DashboardButton("Hide physical input");
    unhide = new DashboardButton("Restore physical input");
    isolation->addWidget(hide);
    isolation->addWidget(unhide);
    auto *feedback = dashboard::card("Game feedback");
    auto *choices = new QVBoxLayout;
    choices->setSpacing(8);
    for (std::size_t index = 0; index < feedbackOptions.size(); ++index) {
        const auto &entry = feedbackOptions[index];
        auto *option = new FeedbackCheck(entry.label);
        option->setChecked(true);
        option->setToolTip(entry.description);
        forwardingOptions[index] = option;
        choices->addWidget(option);
        connect(option, &QCheckBox::toggled, this, [this] { updateForwarding(); });
    }
    feedback->addLayout(choices);
    auto *management = new QVBoxLayout;
    management->setSpacing(16);
    management->addWidget(emulation->parentWidget());
    management->addWidget(isolation->parentWidget());
    management->addStretch();
    layout->addWidget(feedback->parentWidget(), 2, Qt::AlignTop);
    layout->addLayout(management, 1);
    connect(virtualModel, &QComboBox::activated, this, [this] { applyVirtualModel(); });
    scroll->setWidget(page);
    page->setAutoFillBackground(false);
    pages->addWidget(scroll);

    connect(virtualButton, &QPushButton::clicked, this, [this] {
        if (running)
            stopVirtual();
        else
            startVirtual();
    });
    connect(&attach, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
        if (error == QProcess::FailedToStart)
            showMessage(attach.errorString());
        updateControls();
    });
    connect(&attach, &QProcess::stateChanged, this, [this] { updateControls(); });
    connect(&attach, &QProcess::finished, this, [this](int code, QProcess::ExitStatus exit) {
        const auto output = QString::fromLocal8Bit(attach.readAllStandardOutput()).trimmed();
        const auto error = QString::fromLocal8Bit(attach.readAllStandardError()).trimmed();
        if (code != 0 || exit != QProcess::NormalExit)
            showMessage(error.isEmpty() ? (output.isEmpty() ? "USB/IP attach failed" : output) : error);
        else
            showMessage(output);
    });
    connect(hide, &QPushButton::clicked, this, [this] { setManualVisibility(true); });
    connect(unhide, &QPushButton::clicked, this, [this] { setManualVisibility(false); });
}

QJsonObject Window::forwardingSettings() const
{
    QJsonObject channels;
    for (std::size_t index = 0; index < feedbackOptions.size(); ++index)
        channels.insert(feedbackOptions[index].key, forwardingOptions[index]->isChecked());
    return channels;
}

void Window::updateForwarding()
{
    run({{"op", "forwarding"}, {"channels", forwardingSettings()}, {"settings", settings()}});
}

void Window::loadSettings(const QJsonObject &data)
{
    const QSignalBlocker blockMute(mute), blockL2(l2), blockR2(r2);
    const auto rgb = data.value("color").toArray();
    color = QColor(0, 85, 255);
    if (rgb.size() == 3) {
        const auto channel = [&rgb](int i) { return qBound(0, rgb.at(i).toInt(), 255); };
        color = QColor(channel(0), channel(1), channel(2));
    }
    selectLightbarColor();
    const int oldMask = qBound(0, data.value("player_leds").toInt(4), 31);
    // Earlier profiles could store arbitrary masks. Keep their number of lit LEDs.
    const auto count = std::bitset<5>(oldMask).count();
    for (auto *option : playerPatterns->buttons())
        option->setChecked(count > 0 && playerPatterns->id(option) == playerMasks[count - 1]);
    mute->setCurrentIndex(qBound(0, data.value("mute_led").toInt(), 2));
    l2->setValue(data.value("left_trigger").toInt());
    r2->setValue(data.value("right_trigger").toInt());
}

QJsonObject Window::settings() const
{
    return {{"color", QJsonArray{color.red(), color.green(), color.blue()}},
            {"player_leds", selectedPlayerMask()}, {"mute_led", mute->currentIndex()},
            {"left_trigger", l2->value()}, {"right_trigger", r2->value()}};
}

int Window::selectedPlayerMask() const
{
    for (auto *option : playerPatterns->buttons()) {
        if (option->isChecked())
            return playerPatterns->id(option);
    }
    return 0;
}

void Window::selectLightbarColor()
{
    colorValue->setText(color.name().toUpper());
    palette->setColor(color);
}

void Window::applyOutput()
{
    if (connected)
        run({{"op", "apply"}, {"settings", settings()}});
}
