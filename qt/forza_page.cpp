// SPDX-License-Identifier: GPL-3.0-only
#include "forza_page.h"
#include "dashboard.h"
#include "forza_preferences.h"
#include "widgets.h"

#include <QDoubleSpinBox>
#include <QEvent>
#include <QGridLayout>
#include <QLineEdit>
#include <QLocale>
#include <QScrollArea>
#include <QSignalBlocker>
#include <QSlider>
#include <QSpinBox>
#include <QTimer>
#include <QToolTip>

#include <cmath>
#include <initializer_list>
#include <utility>

namespace {

class Toggle final : public ClickControl<QCheckBox> {
public:
    explicit Toggle(const QString &label) : ClickControl(label)
    {
        setFocusPolicy(Qt::StrongFocus);
    }

    QSize sizeHint() const override
    {
        const int labelWidth = text().isEmpty() ? 0 : fontMetrics().horizontalAdvance(text()) + 10;
        return {40 + labelWidth, 32};
    }

protected:
    bool hitButton(const QPoint &point) const override { return rect().contains(point); }

    void paintEvent(QPaintEvent *) override
    {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        const QRectF track(1, (height() - 20) / 2.0, 36, 20);
        painter.setPen(hasFocus() ? QColor("#b1c8e4") : QColor("#535866"));
        painter.setBrush(isChecked() ? QColor("#82a8d7") : QColor("#292c34"));
        painter.drawRoundedRect(track, 10, 10);
        painter.setPen(Qt::NoPen);
        painter.setBrush(isChecked() ? QColor("#14283e") : QColor("#c4c7cf"));
        painter.drawEllipse(QPointF(isChecked() ? 27 : 11, track.center().y()), 6, 6);
        painter.setPen(palette().color(QPalette::WindowText));
        painter.drawText(rect().adjusted(48, 0, 0, 0), Qt::AlignVCenter | Qt::AlignLeft, text());
    }
};

class SettingSpinBox final : public QDoubleSpinBox {
protected:
    QString textFromValue(double value) const override
    {
        auto text = QDoubleSpinBox::textFromValue(value);
        if (text.contains(locale().decimalPoint())) {
            const auto zero = locale().zeroDigit();
            while (text.endsWith(zero))
                text.chop(zero.size());
            if (text.endsWith(locale().decimalPoint()))
                text.chop(locale().decimalPoint().size());
        }
        return text;
    }
};

class SliderValueEdit final : public QLineEdit {
protected:
    void focusInEvent(QFocusEvent *event) override
    {
        QLineEdit::focusInEvent(event);
        QTimer::singleShot(0, this, [this] {
            if (hasFocus())
                selectAll();
        });
    }
};

struct EffectField {
    const char *key;
    const char *label;
    const char *help;
    double maximum = 0;
    int decimals = 0;
    double minimum = 0;
};

struct Section {
    const char *label;
    const char *preview;
    std::initializer_list<EffectField> fields;
};

const Section sections[]{
    {"Grip vibration", "grips", {
        {"enable_body_haptics", "Enable vibration", "Turns all Forza vibration in the grips on or off."},
        {"body_haptics_intensity", "Overall intensity", "Scales all Forza vibration in the grips.", 2, 2},
    }},
    {"Engine", "engine", {
        {"enable_engine_haptics", "Enable engine vibration", "Vibration from engine RPM and throttle input."},
        {"engine_haptics_simulation", "Simulation", "Models cylinder firing and piston inertia from FH6 telemetry. Uses HD haptics when the controller's PCM output is available."},
        {"engine_haptics_frequency_scale", "Simulation frequency scale (%)", "Scales all simulated frequencies together. 75% makes the vibration frequencies a quarter lower.", 100, 0, 40},
        {"engine_haptics_intensity", "Engine intensity", "Strength of the engine vibration.", 2, 2},
        {"engine_haptics_max_hz", "Engine frequency (Hz)", "Frequency at maximum RPM over Bluetooth with Simulation off. The engine starts at 18 Hz.", 120, 0, 24},
    }},
    {"High RPM", "redline", {
        {"enable_grip_redline_haptics", "Enable high-RPM vibration", "Adds a short repeating pulse from 88% of maximum engine RPM."},
        {"redline_haptics_intensity", "High-RPM intensity", "Strength of the pulse in both grips.", 2, 2},
        {"redline_haptics_hz", "High-RPM frequency (Hz)", "Frequency of the vibration inside each pulse over Bluetooth.", 120, 0, 24},
    }},
    {"Road and water", "road", {
        {"enable_road_haptics", "Enable road vibration", "Vibration from road texture and water under the wheels."},
        {"road_haptics_simulation", "Surface simulation", "Uses each wheel's surface rumble, puddles, rumble strips and suspension movement from FH6."},
        {"road_haptics_intensity", "Road intensity", "Strength of the vibration from road texture and water.", 2, 2},
        {"road_haptics_max_hz", "Road frequency (Hz)", "Sets the upper edge of the road texture band for HD haptics.", 120, 0, 40},
    }},
    {"Tyre slip", "slip", {
        {"enable_slip_haptics", "Enable tyre-slip vibration", "Vibration when the tyres lose grip."},
        {"tire_simulation", "Tire simulation", "Uses per-wheel slip, rotation, braking and driven axle to model loss and recovery of grip."},
        {"slip_haptics_intensity", "Tyre-slip intensity", "Strength of vibration from tyre slip.", 2, 2},
        {"slip_haptics_hz", "Tyre-slip frequency (Hz)", "Frequency of tyre-slip vibration over Bluetooth.", 120, 0, 24},
    }},
    {"Gear changes", "gear_shift", {
        {"enable_grip_gear_shift_haptics", "Enable gear-change pulse", "Plays a short pulse in the grips when the gear changes."},
        {"transmission_simulation", "Transmission simulation", "Models torque interruption, re-engagement and sudden throttle lift from FH6 telemetry."},
        {"gear_shift_haptics_intensity", "Gear-change intensity", "Strength of the short pulse.", 2, 2},
        {"gear_shift_haptics_hz", "Gear-change frequency (Hz)", "Frequency within each gear-change pulse over Bluetooth.", 120, 0, 24},
    }},
    {"Brake trigger", "brake", {
        {"enable_brake_resistance", "Enable L2 resistance", "Increases resistance as you squeeze the brake trigger."},
        {"brake_max_level", "Maximum L2 resistance", "Sets the resistance at full trigger travel. Level 0 releases L2.", 8},
    }},
    {"RPM lightbar", "lightbar", {
        {"enable_tachometer_lightbar", "Enable RPM lightbar", "Changes the lightbar colour as engine RPM rises."},
        {"tachometer_brightness", "Brightness", "Scales the lightbar brightness.", 1, 2},
    }},
    {"Gear LEDs", "gear_leds", {
        {"enable_gear_player_leds", "Enable gear LEDs", "Shows the current gear with the player LEDs."},
        {"gear_leds_max_gear", "Highest displayed gear", "Caps the number of gear positions shown by the player LEDs.", 5, 0, 1},
    }},
};

class SettingHelp final : public QLabel {
public:
    SettingHelp() : QLabel("i")
    {
        setProperty("role", "settingHelp");
        setObjectName("forzaHelpIcon");
        setFixedSize(16, 16);
        setAlignment(Qt::AlignCenter);
        setAttribute(Qt::WA_Hover);
        setCursor(Qt::WhatsThisCursor);
    }

protected:
    void enterEvent(QEnterEvent *event) override
    {
        QLabel::enterEvent(event);
        QToolTip::showText(event->globalPosition().toPoint(), toolTip(), this, rect());
    }

    void leaveEvent(QEvent *event) override
    {
        QToolTip::hideText();
        QLabel::leaveEvent(event);
    }

    bool event(QEvent *event) override
    {
        if (event->type() == QEvent::ToolTip)
            return true;
        return QLabel::event(event);
    }
};

void addSettingHelp(QBoxLayout &row, QWidget &control, const QString &description)
{
    if (description.isEmpty())
        return;
    const auto tooltip = QString("<p style=\"white-space: normal\">%1</p>").arg(description.toHtmlEscaped());
    control.setAccessibleDescription(description);
    auto *icon = new SettingHelp;
    icon->setToolTip(tooltip);
    icon->setAccessibleName("About " + control.accessibleName());
    icon->setAccessibleDescription(description);
    row.addWidget(icon, 0, Qt::AlignVCenter);
}

QWidget *settingLabel(const QString &title, QWidget &control, const QString &description = {})
{
    auto *widget = new QWidget;
    auto *row = new QHBoxLayout(widget);
    row->setContentsMargins(0, 0, 0, 0);
    row->setSpacing(8);
    auto *caption = dashboard::label(title, "muted");
    caption->setBuddy(&control);
    row->addWidget(caption);
    addSettingHelp(*row, control, description);
    row->addStretch();
    return widget;
}

class SettingRow final : public QWidget {
public:
    SettingRow(const QString &title, QWidget &control, const QString &description, QWidget *action = nullptr)
    {
        setAttribute(Qt::WA_Hover);
        auto *layout = new QHBoxLayout(this);
        layout->setContentsMargins(8, 3, 8, 3);
        layout->setSpacing(16);
        layout->addWidget(settingLabel(title, control, description), 1);
        layout->addWidget(&control, 0, Qt::AlignRight | Qt::AlignVCenter);
        if (action)
            layout->addWidget(action);
    }

protected:
    bool event(QEvent *event) override
    {
        if (event->type() == QEvent::HoverEnter || event->type() == QEvent::HoverLeave) {
            hovered = event->type() == QEvent::HoverEnter;
            update();
        }
        return QWidget::event(event);
    }

    void paintEvent(QPaintEvent *) override
    {
        if (hovered) {
            QPainter painter(this);
            painter.setRenderHint(QPainter::Antialiasing);
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor("#1c1c22"));
            painter.drawRoundedRect(rect(), 6, 6);
        }
    }

private:
    bool hovered{};
};

} // namespace

ForzaPage::ForzaPage(QJsonObject defaults, Configure configure, Preview preview)
    : configure(std::move(configure)), preview(std::move(preview)), defaults(std::move(defaults))
{
    settings = defaultSettings();

    auto *page = new QVBoxLayout(this);
    page->setContentsMargins(0, 0, 0, 0);
    auto *scroll = new QScrollArea;
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    page->addWidget(scroll);
    auto *container = new QWidget;
    auto *layout = new QVBoxLayout(container);
    layout->setSizeConstraint(QLayout::SetMinimumSize);
    layout->setContentsMargins(0, 0, 8, 0);
    layout->setSpacing(16);

    auto *telemetry = dashboard::card("Telemetry");
    auto *listener = new QHBoxLayout;
    listener->setSpacing(8);
    listen = new Toggle("Listen for telemetry");
    listen->setAccessibleName("Listen for telemetry");
    statusDot = dashboard::label(QStringLiteral("●"), "muted");
    status = dashboard::label({}, "muted");
    listener->addWidget(listen);
    listener->addStretch();
    listener->addWidget(statusDot);
    listener->addWidget(status);
    telemetry->addLayout(listener);
    auto *address = new QGridLayout;
    address->setHorizontalSpacing(12);
    address->setVerticalSpacing(4);
    address->setColumnStretch(0, 1);
    host = new QLineEdit(setting("network", "udp_host").toString());
    connect(host, &QLineEdit::editingFinished, this, [this] {
        edit("network", "udp_host", host->text().trimmed());
        host->setText(setting("network", "udp_host").toString());
    });
    port = new QSpinBox;
    port->setButtonSymbols(QAbstractSpinBox::NoButtons);
    port->setRange(1, 65535);
    port->setValue(setting("network", "udp_port").toInt());
    port->setKeyboardTracking(false);
    port->setFixedWidth(128);
    port->installEventFilter(this);
    connect(port, &QSpinBox::valueChanged, this, [this](int value) {
        if (!edit("network", "udp_port", value)) {
            const QSignalBlocker blocker(port);
            port->setValue(setting("network", "udp_port").toInt());
        }
    });
    host->setAccessibleName("UDP host");
    port->setAccessibleName("UDP port");
    address->addWidget(settingLabel("Host", *host), 0, 0);
    address->addWidget(settingLabel("Port", *port), 0, 1);
    address->addWidget(host, 1, 0);
    address->addWidget(port, 1, 1);
    telemetry->addLayout(address);
    errorLabel = dashboard::label({}, "muted");
    errorLabel->setTextFormat(Qt::PlainText);
    errorLabel->setStyleSheet("color: #e0a793");
    errorLabel->setWordWrap(true);
    errorLabel->hide();
    telemetry->addWidget(errorLabel);
    layout->addWidget(telemetry->parentWidget());
    connect(listen, &QCheckBox::toggled, this, [this](bool enabled) {
        auto next = settings;
        next.insert("listen", enabled);
        const bool applied = commit(next);
        if (!applied) {
            const QSignalBlocker blocker(listen);
            listen->setChecked(!enabled);
        }
        if (applied)
            updateStatus(connected, false);
    });

    auto *settingsCard = dashboard::card("Settings");
    groups = new QVBoxLayout;
    groups->setSpacing(16);
    settingsCard->addLayout(groups);
    layout->addWidget(settingsCard->parentWidget());
    layout->addStretch();

    showSettings();
    updateStatus(false, {});
    scroll->setWidget(container);
}

bool ForzaPage::eventFilter(QObject *watched, QEvent *event)
{
    if (event->type() == QEvent::Wheel) {
        event->ignore();
        return true;
    }
    return QWidget::eventFilter(watched, event);
}

void ForzaPage::updateStatus(bool isConnected, QJsonValue receiving)
{
    connected = isConnected;
    QString text = "Off";
    const char *color = "#767b87";
    if (listen->isChecked()) {
        if (!connected) {
            text = "Waiting for a controller";
        } else if (receiving.toBool()) {
            text = "Receiving telemetry";
            color = "#8eb9e9";
        } else if (receiving.isBool()) {
            text = "Waiting for driving data";
            color = "#bdab82";
        } else {
            text = "Listener unavailable";
            color = "#d89984";
        }
    }
    if (status->text() != text) {
        status->setText(text);
        statusDot->setStyleSheet(QString("color: %1").arg(color));
    }
}

void ForzaPage::controllerConnected()
{
    connected = true;
    if (listen->isChecked())
        apply(true, settings);
}

bool ForzaPage::apply(bool enabled, const QJsonObject &values)
{
    const auto error = configure(enabled, values.value("network").toObject(), values.value("effects").toObject());
    errorLabel->setText(error);
    errorLabel->setVisible(!error.isEmpty());
    return error.isEmpty();
}

bool ForzaPage::commit(const QJsonObject &next)
{
    if (next == settings)
        return true;
    if (!apply(next.value("listen").toBool() && connected, next))
        return false;
    settings = next;

    return true;
}

QJsonObject ForzaPage::defaultSettings() const
{
    return normalizeForzaSettings({}, defaults);
}

QString ForzaPage::error() const
{
    return errorLabel->text();
}

bool ForzaPage::loadSnapshot(const QJsonObject &values)
{
    const auto next = normalizeForzaSettings(values, defaults);
    const bool tuningChanged = next.value("network") != settings.value("network")
        || next.value("effects") != settings.value("effects");
    if (!apply(next.value("listen").toBool() && connected, next))
        return false;
    settings = next;
    const QSignalBlocker blockHost(host), blockPort(port), blockListen(listen);
    host->setText(setting("network", "udp_host").toString());
    port->setValue(setting("network", "udp_port").toInt());
    listen->setChecked(settings.value("listen").toBool());
    if (tuningChanged)
        showSettings();
    updateStatus(connected, false);
    return true;
}

void ForzaPage::showSettings()
{
    while (auto *item = groups->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    for (const auto &group : sections) {
        auto *section = new QWidget;
        section->setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Minimum);
        auto *layout = new QVBoxLayout(section);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->setSpacing(8);
        if (groups->count() > 0) {
            auto *divider = new QWidget;
            divider->setFixedHeight(1);
            divider->setStyleSheet("background: #292930;");
            layout->addWidget(divider);
        }
        layout->addWidget(dashboard::label(group.label, "muted"));
        auto *rows = new QVBoxLayout;
        rows->setSpacing(2);
        for (const auto &field : group.fields) {
            auto *control = effectEditor(field.key, field.label, field.minimum, field.maximum, field.decimals);
            DashboardButton *test = nullptr;
            if (&field == group.fields.begin()) {
                test = new DashboardButton("Test");
                test->setAccessibleName(QString("Test %1").arg(group.label));
                connect(test, &QPushButton::clicked, this, [this, effect = QString(group.preview)] {
                    preview(effect, settings.value("effects").toObject());
                });
            }
            rows->addWidget(new SettingRow(field.label, *control, field.help, test));
        }
        layout->addLayout(rows);
        groups->addWidget(section);
    }
}

QJsonValue ForzaPage::setting(const QString &scope, const QString &key) const
{
    return settings.value(scope).toObject().value(key);
}

bool ForzaPage::edit(const QString &scope, const QString &key, const QJsonValue &value)
{
    auto next = settings;
    auto values = next.value(scope).toObject();
    values.insert(key, value);
    next.insert(scope, values);
    return commit(next);
}

QWidget *ForzaPage::effectEditor(const QString &key, const QString &label, double minimum, double maximum, int decimals)
{
    const auto change = [this, key](const QJsonValue &next) { return edit("effects", key, next); };
    const auto saved = [this, key] { return setting("effects", key); };
    if (maximum == 0) {
        auto *check = new Toggle({});
        check->setAccessibleName(label);
        check->setChecked(saved().toBool());
        connect(check, &QCheckBox::toggled, this, [check, change, saved](bool checked) {
            if (!change(checked)) {
                const QSignalBlocker blocker(check);
                check->setChecked(saved().toBool());
            }
        });
        return check;
    }

    auto *control = new QWidget;
    control->setAccessibleName(label);
    auto *layout = new QHBoxLayout(control);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(8);
    if (maximum - minimum <= 8) {
        const int scale = decimals == 0 ? 1 : 100;
        auto *slider = new QSlider(Qt::Horizontal);
        slider->setAccessibleName(label);
        slider->setFixedWidth(128);
        slider->setRange(qRound(minimum * scale), qRound(maximum * scale));
        slider->setValue(qRound(saved().toDouble() * scale));
        slider->setPageStep(decimals == 0 ? 1 : 10);
        slider->setTracking(false);
        slider->installEventFilter(this);
        auto *readout = new SliderValueEdit;
        readout->setProperty("role", "sliderValue");
        readout->setAccessibleName(label + " value");
        readout->setFixedWidth(64);
        readout->setAlignment(Qt::AlignRight | Qt::AlignVCenter);
        const auto display = [readout, scale, decimals](int value) {
            readout->setText(QLocale().toString(double(value) / scale, 'f', decimals));
        };
        display(slider->value());
        connect(slider, &QSlider::sliderMoved, this, display);
        connect(slider, &QSlider::valueChanged, this, [slider, change, saved, display, scale](int value) {
            if (!change(double(value) / scale)) {
                const QSignalBlocker blocker(slider);
                slider->setValue(qRound(saved().toDouble() * scale));
            }
            display(slider->value());
        });
        connect(readout, &QLineEdit::editingFinished, this, [readout, slider, display, minimum, maximum, scale] {
            auto text = readout->text().trimmed();
            auto locale = QLocale();
            locale.setNumberOptions(QLocale::RejectGroupSeparator);
            bool valid = false;
            double value = locale.toDouble(text, &valid);
            if (!valid)
                value = text.replace(',', '.').toDouble(&valid);
            if (valid && std::isfinite(value))
                slider->setValue(qRound(qBound(minimum, value, maximum) * scale));
            display(slider->value());
        });
        layout->addWidget(slider);
        layout->addWidget(readout);
        control->setFocusProxy(slider);
        return control;
    }

    auto *spin = new SettingSpinBox;
    spin->setAccessibleName(label);
    spin->setButtonSymbols(QAbstractSpinBox::NoButtons);
    spin->setDecimals(decimals);
    spin->setRange(minimum, maximum);
    spin->setSingleStep(decimals == 0 ? 1.0 : 0.1);
    spin->setKeyboardTracking(false);
    spin->setValue(saved().toDouble());
    spin->setFixedWidth(80);
    spin->installEventFilter(this);
    connect(spin, &QDoubleSpinBox::valueChanged, this, [spin, change, saved](double number) {
        if (!change(number)) {
            const QSignalBlocker blocker(spin);
            spin->setValue(saved().toDouble());
        }
    });
    const bool percent = label.endsWith("(%)");
    const auto rangeText = QStringLiteral("%1–%2 %3").arg(minimum).arg(maximum).arg(percent ? "%" : "Hz");
    auto *range = dashboard::label(rangeText, "muted");
    range->setObjectName(percent ? "forzaPercentRange" : "forzaFrequencyRange");
    layout->addWidget(range);
    layout->addWidget(spin);
    control->setFocusProxy(spin);
    return control;
}
