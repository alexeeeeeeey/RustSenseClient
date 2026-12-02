// SPDX-License-Identifier: GPL-3.0-only
#include "dashboard.h"
#include "forza_page.h"
#include "forza_preferences.h"
#include "profile_list.h"
#include "profile_store.h"
#include "widgets.h"
#ifdef Q_OS_WIN
#include "hidhide.h"
#endif

#include <QApplication>
#include <QCheckBox>
#include <QDoubleSpinBox>
#include <QEnterEvent>
#include <QEventLoop>
#include <QHoverEvent>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLineEdit>
#include <QScrollArea>
#include <QScrollBar>
#include <QSettings>
#include <QSlider>
#include <QSpinBox>
#include <QTemporaryDir>
#include <QToolTip>

#include <cstdlib>
#include <iostream>

namespace {

void check(bool condition, const char *description)
{
    if (!condition) {
        std::cerr << description << '\n';
        std::exit(1);
    }
}

QJsonObject defaults()
{
    return {
        {"profile", QJsonObject{{"enable_body_haptics", true}, {"body_haptics_intensity", 1.0},
                                 {"enable_engine_haptics", true}, {"engine_haptics_intensity", 0.8},
                                 {"engine_haptics_simulation", false},
                                 {"engine_haptics_frequency_scale", 100},
                                 {"engine_haptics_max_hz", 55}, {"enable_grip_redline_haptics", true},
                                 {"redline_haptics_intensity", 1.6}, {"redline_haptics_hz", 67},
                                 {"enable_road_haptics", true}, {"road_haptics_intensity", 1.6},
                                 {"road_haptics_simulation", false},
                                 {"road_haptics_max_hz", 90}, {"enable_slip_haptics", true},
                                 {"tire_simulation", false}, {"transmission_simulation", false},
                                 {"slip_haptics_intensity", 1.0}, {"slip_haptics_hz", 82},
                                 {"enable_grip_gear_shift_haptics", true}, {"gear_shift_haptics_intensity", 0.84},
                                 {"gear_shift_haptics_hz", 53},
                                 {"enable_brake_resistance", true}, {"brake_max_level", 4},
                                 {"enable_tachometer_lightbar", true}, {"tachometer_brightness", 1.0},
                                 {"enable_gear_player_leds", false}, {"gear_leds_max_gear", 5}}},
        {"network", QJsonObject{{"udp_port", 5310}, {"udp_host", "127.0.0.1"}}},
    };
}

void checkSavedSettings()
{
    const auto source = QJsonDocument::fromJson(R"({
        "profiles":{"Default":{"body_haptics_intensity":0.6},
                    "Original":{"enable_trigger_feedback":false,"brake_max_force":130,"throttle_max_force":1},
                    "Classic":{}},
        "globals":{"udp_port":5311,"unused":"value"},
        "active_profile":"Original"
    })").object();
    const auto settings = normalizeForzaSettings(migrateForzaSettings(source), defaults());
    const auto effects = settings.value("effects").toObject();
    const auto network = settings.value("network").toObject();
    check(!effects.value("enable_brake_resistance").toBool() && effects.value("brake_max_level").toInt() == 4
          && effects.value("body_haptics_intensity").toDouble() == 1.0 && !effects.contains("throttle_max_force"),
          "Migrate the brake level and disabled trigger setting while dropping obsolete effects");
    check(network.value("udp_port").toInt() == 5311 && network.value("udp_host").toString() == "127.0.0.1"
          && !network.contains("unused"), "Retain valid connection settings and provide defaults");
    check(normalizeForzaSettings(settings, defaults()) == settings, "Preferences normalization is idempotent");
}

void checkRestoreDefaults()
{
    const auto restored = ProfileStore::restoreDefaults();
    const auto forza = restored.value("forza").toObject();
    const auto network = forza.value("network").toObject();
    const auto effects = forza.value("effects").toObject();
    check(!forza.value("listen").toBool() && network.value("udp_host").toString() == "127.0.0.1"
          && network.value("udp_port").toInt() == 20777,
          "Restore the saved address with the Forza listener off");
    check(normalizeForzaSettings(forza, defaults()) == forza
          && effects.value("engine_haptics_intensity").toDouble() == 0.9
          && effects.value("gear_shift_haptics_intensity").toDouble() == 0.9
          && effects.value("engine_haptics_simulation").toBool()
          && effects.value("road_haptics_simulation").toBool()
          && effects.value("tire_simulation").toBool()
          && effects.value("transmission_simulation").toBool(),
          "Restore a complete, valid Forza profile with the captured tuning");

    const auto output = restored.value("output").toObject();
    check(output == QJsonObject{{"color", QJsonArray{255, 0, 251}}, {"player_leds", 0},
                                 {"mute_led", 0}, {"left_trigger", 0}, {"right_trigger", 0}},
          "Restore Lighting & effects from the captured profile");
    const auto forwarding = restored.value("forwarding").toObject();
    check(restored.value("model").toString() == "ds"
          && forwarding == QJsonObject{{"rumble", true}, {"triggers", true}, {"lightbar", true},
                                       {"player_leds", true}, {"mute_led", true},
                                       {"game_haptics", true}, {"game_speaker", true}},
          "Restore DualSense with all feedback channels checked");
}

void checkProfileChrome()
{
    QWidget shell;
    shell.setAttribute(Qt::WA_DontShowOnScreen);
    shell.setStyleSheet(dashboard::theme());
    auto *layout = new QVBoxLayout(&shell);
    auto *profiles = new DashboardCombo;
    profiles->addItems({"Default", "Forza", "Evening"});
    profiles->setCurrentIndex(1);
    layout->addWidget(profiles);
    shell.resize(420, 80);
    shell.show();
    profiles->showPopup();
    QApplication::processEvents();
    check(profiles->view()->isVisible() && profiles->currentText() == "Forza"
          && profiles->view()->visualRect(profiles->model()->index(1, 0)).height() >= 36,
          "Show a styled popup with a roomy selected option");

    const auto snapshot = qEnvironmentVariable("RUSTSENSE_TEST_PROFILE_CHROME");
    if (!snapshot.isEmpty())
        check(profiles->view()->window()->grab().save(snapshot + "-dropdown.png"), "Capture the dropdown preview");
    profiles->hidePopup();

    ProfileDeleteDialog dialog("Forza", &shell);
    dialog.setAttribute(Qt::WA_DontShowOnScreen);
    dialog.show();
    QApplication::processEvents();
    QPushButton *cancel = nullptr;
    QPushButton *remove = nullptr;
    for (auto *button : dialog.findChildren<QPushButton *>()) {
        if (button->text() == "Cancel")
            cancel = button;
        if (button->text() == "Delete")
            remove = button;
    }
    check(cancel && remove && cancel->isDefault() && !remove->isDefault(),
          "Make Cancel the default action in the delete dialog");
    if (!snapshot.isEmpty())
        check(dialog.grab().save(snapshot + "-delete.png"), "Capture the deletion confirmation");
    QKeyEvent escape(QEvent::KeyPress, Qt::Key_Escape, Qt::NoModifier);
    QApplication::sendEvent(&dialog, &escape);
    check(!dialog.isVisible() && dialog.result() == QDialog::Rejected, "Escape cancels profile deletion");
    dialog.show();
    remove->click();
    check(dialog.result() == QDialog::Accepted, "The explicit Delete button confirms the action");
}

void checkProfileStore(const QTemporaryDir &directory)
{
    ProfileStore store{directory.filePath("profiles"), {
        {"Driving", {{"model", "xbox"}, {"output", QJsonObject{{"color", "blue"}}}}},
        {"Standard", {{"model", "ds"}}},
    }};
    check(store.save().isEmpty(), "Save application profiles to the selected directory");
    const auto savedDriving = store.profiles.first().settings;
    auto working = savedDriving;
    working.insert("model", "ds4");
    ProfileStore reloaded{store.directory, {}};
    check(reloaded.load().isEmpty() && reloaded.profiles.first().settings == savedDriving,
          "Keep the saved snapshot until an explicit save");
    check(reloaded.indexOf("DRIVING") == 0, "Identify duplicate profile names by case-insensitive comparison");

    store.profiles[0].name = "Racing";
    store.profiles[0].settings = working;
    store.profiles.move(0, 1);
    store.directory = directory.filePath("new-location");
    check(store.save().isEmpty(), "Save a reordered list to the new location");
    reloaded.directory = store.directory;
    check(reloaded.load().isEmpty() && reloaded.indexOf("Racing") == 1
          && reloaded.profiles.at(1).settings == working,
          "Reload the order, renamed profile and updated snapshot from the new location");

    store.profiles.removeAt(1);
    check(store.save().isEmpty() && reloaded.load().isEmpty()
          && reloaded.profiles.size() == 1 && reloaded.profiles.first().name == "Standard",
          "Delete a saved profile and keep the remaining profile");
    store.profiles.removeFirst();
    check(store.save().isEmpty() && reloaded.load().isEmpty() && reloaded.profiles.isEmpty(),
          "Persist an empty profile list after the final profile is deleted");
}

void checkPage(const QTemporaryDir &directory)
{
    QSettings::setDefaultFormat(QSettings::IniFormat);
    QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, directory.path());
    bool listening = false;
    QJsonObject configured;
    QJsonObject liveEffects;
    QString previewed;
    QJsonObject previewSettings;
    ForzaPage page(defaults(), [&](bool enabled, const QJsonObject &network, const QJsonObject &effects) {
        if (network.value("udp_host").toString() == "invalid")
            return QString("Invalid host");
        listening = enabled;
        configured = network;
        liveEffects = effects;
        return QString{};
    }, [&](const QString &effect, const QJsonObject &values) {
        previewed = effect;
        previewSettings = values;
    });
    page.setAttribute(Qt::WA_DontShowOnScreen);
    page.setObjectName("shell");
    page.setPalette(dashboard::graphitePalette());
    page.setStyleSheet(dashboard::theme());
    page.resize(780, 360);
    page.show();
    QApplication::processEvents();

    auto *scroll = page.findChild<QScrollArea *>();
    auto *host = page.findChild<QLineEdit *>();
    auto *port = page.findChild<QSpinBox *>();
    auto *toggle = page.findChild<QCheckBox *>();
    const auto icons = page.findChildren<QLabel *>("forzaHelpIcon");
    check(toggle->cursor().shape() == Qt::PointingHandCursor && host->cursor().shape() == Qt::IBeamCursor,
          "Use action and text cursors for the corresponding Forza controls");
    check(icons.size() == 28, "Show one help icon for each effect setting");
    for (const auto *icon : icons)
        check(!icon->toolTip().isEmpty() && !icon->accessibleDescription().isEmpty()
              && icon->cursor().shape() == Qt::WhatsThisCursor, "Indicate and explain each setting on hover");
    check(host->toolTip().isEmpty() && port->toolTip().isEmpty(), "Keep the host and port free of tooltips");
    check(toggle->accessibleDescription().isEmpty(), "Keep the listener free of tooltip text");
    const auto frequencyRanges = page.findChildren<QLabel *>("forzaFrequencyRange");
    check(frequencyRanges.size() == 5, "Show the range beside every vibration frequency");
    int roadRanges = 0;
    for (const auto *range : frequencyRanges) {
        check(range->text() == QStringLiteral("24–120 Hz") || range->text() == QStringLiteral("40–120 Hz"),
              "Show valid frequency bounds in Hz");
        roadRanges += range->text() == QStringLiteral("40–120 Hz");
    }
    check(roadRanges == 1, "Show the higher minimum for speed-dependent road vibration");
    const auto *percentRange = page.findChild<QLabel *>("forzaPercentRange");
    check(percentRange && percentRange->text() == QStringLiteral("40–100 %"),
          "Show the engine simulation scale range in percent");

    const auto sliders = page.findChildren<QSlider *>();
    check(sliders.size() == 9, "Use sliders for short ranges");
    QSlider *brightness = nullptr;
    for (auto *slider : sliders) {
        check(slider->cursor().shape() == Qt::ArrowCursor, "Keep the default cursor over sliders");
        if (slider->accessibleName() == "Brightness")
            brightness = slider;
    }
    QLineEdit *engineValue = nullptr;
    QLineEdit *brightnessValue = nullptr;
    for (auto *field : page.findChildren<QLineEdit *>()) {
        if (field->accessibleName() == "Engine intensity value")
            engineValue = field;
        if (field->accessibleName() == "Brightness value")
            brightnessValue = field;
    }
    check(engineValue && brightnessValue && brightness, "Provide editable values alongside sliders");
    const auto enterValue = [](QLineEdit *field, const QString &value) {
        field->setText(value);
        QMetaObject::invokeMethod(field, "editingFinished", Qt::DirectConnection);
    };
    enterValue(brightnessValue, "-1");
    check(brightness->value() == 0, "Clamp typed values to the slider minimum");
    enterValue(brightnessValue, "2");
    check(brightness->value() == 100
          && page.snapshot().value("effects").toObject().value("tachometer_brightness").toDouble() == 1.0,
          "Clamp typed values to the slider maximum and apply the result");
    const auto clampedText = brightnessValue->text();
    enterValue(brightnessValue, "invalid");
    check(brightnessValue->text() == clampedText, "Restore the last valid value after invalid input");
    enterValue(engineValue, "1,10");
    const auto testButtons = page.findChildren<QPushButton *>();
    check(testButtons.size() == 9, "Provide one test button for each configurable effect group");
    for (auto *button : testButtons) {
        if (button->accessibleName() == "Test Engine")
            button->click();
    }
    check(previewed == "engine" && previewSettings.value("engine_haptics_max_hz").toInt() == 55
          && previewSettings.value("engine_haptics_intensity").toDouble() == 1.1 && !listening,
          "Preview the current frequency and slider value even with the telemetry listener off");
    QCheckBox *simulation = nullptr;
    QCheckBox *surface = nullptr;
    for (auto *option : page.findChildren<QCheckBox *>()) {
        if (option->accessibleName() == "Simulation")
            simulation = option;
        if (option->accessibleName() == "Surface simulation")
            surface = option;
    }
    check(simulation && !simulation->isChecked(), "Default to the existing engine vibration mode");
    QDoubleSpinBox *engineScale = nullptr;
    for (auto *editor : page.findChildren<QDoubleSpinBox *>()) {
        if (editor->accessibleName() == "Simulation frequency scale (%)")
            engineScale = editor;
    }
    check(engineScale && engineScale->value() == 100 && engineScale->minimum() == 40,
          "Keep the original engine frequencies by default");
    check(surface && !surface->isChecked(), "Default to the existing road vibration mode");
    auto *icon = icons.first();
    const auto center = icon->rect().center();
    QEnterEvent hover(center, icon->mapTo(&page, center), icon->mapToGlobal(center));
    QApplication::sendEvent(icon, &hover);
    check(QToolTip::text() == icon->toolTip(), "Set tooltip text directly from the enter event without waiting");
    QToolTip::hideText();
    check(page.findChildren<QScrollArea *>().size() == 1 && scroll->widget()->isAncestorOf(host)
          && scroll->widget()->isAncestorOf(port) && scroll->widget()->isAncestorOf(toggle),
          "Scroll the connection controls and settings together");
    page.resize(1500, 360);
    QApplication::processEvents();
    auto *settingRow = icon->parentWidget()->parentWidget();
    check(settingRow->width() >= scroll->viewport()->width() - 64,
          "Give each settings row a hover surface across the card");
    const auto middle = settingRow->rect().center();
    const auto background = [&] { return settingRow->grab().toImage().pixelColor(middle); };
    const auto restingColor = background();
    QHoverEvent rowEnter(QEvent::HoverEnter, settingRow->mapTo(&page, middle),
                         settingRow->mapToGlobal(middle), QPointF(-1, -1));
    QApplication::sendEvent(settingRow, &rowEnter);
    check(background() != restingColor, "Highlight the gap between the label and the control");
    QHoverEvent rowLeave(QEvent::HoverLeave, QPointF(-1, -1),
                         settingRow->mapToGlobal(middle), middle);
    QApplication::sendEvent(settingRow, &rowLeave);
    check(background() == restingColor, "Clear the highlight when the pointer leaves the row");
    int cards = 0;
    bool settingsTitleInsideCard = false;
    for (const auto *panel : scroll->widget()->findChildren<QWidget *>()) {
        if (panel->property("role").toString() == "card") {
            ++cards;
            check(panel->width() >= scroll->viewport()->width() - 24,
                  "Telemetry and settings cards fill the available width on wide windows");
            if (panel->isAncestorOf(icon)) {
                for (const auto *label : panel->findChildren<QLabel *>(QString{}, Qt::FindDirectChildrenOnly))
                    settingsTitleInsideCard |= label->text() == "Settings";
            }
        }
    }
    check(cards > 1, "Check the width of the telemetry card and the settings cards");
    check(settingsTitleInsideCard, "Place the settings title inside the same card as the settings");
    for (const auto *editor : page.findChildren<QAbstractSpinBox *>())
        check(editor->buttonSymbols() == QAbstractSpinBox::NoButtons, "Use buttonless numeric fields");
    auto *bar = scroll->verticalScrollBar();
    check(bar->maximum() > 0, "Settings extend below the fold");
    check(bar->width() == 8, "Use the shared slim scrollbar in Forza");
    const auto before = toggle->mapTo(scroll->viewport(), QPoint{});
    bar->setValue(bar->maximum());
    check(toggle->mapTo(scroll->viewport(), QPoint{}).y() < before.y(), "Scrolling moves the connection block");

    host->setText("::1");
    QMetaObject::invokeMethod(host, "editingFinished", Qt::DirectConnection);
    check(!listening && configured.value("udp_host").toString() == "::1",
          "Address edits are applied while the listener is off");
    page.updateStatus(true, {});
    toggle->setChecked(true);
    check(listening, "Enable the listener with the saved address");
    simulation->click();
    surface->click();
    engineScale->setValue(75);
    check(listening && liveEffects.value("engine_haptics_simulation").toBool()
          && liveEffects.value("road_haptics_simulation").toBool()
          && liveEffects.value("engine_haptics_frequency_scale").toInt() == 75
          && page.snapshot().value("effects").toObject() == liveEffects,
          "Apply simulation to the active listener and capture it in the profile");
    port->setValue(5311);
    check(listening && configured.value("udp_port").toInt() == 5311, "Apply a port edit to the active listener");
    host->setText("invalid");
    QMetaObject::invokeMethod(host, "editingFinished", Qt::DirectConnection);
    check(listening && host->text() == "::1", "Reject invalid edits and keep the active address");
    const auto modified = page.snapshot();
    check(modified.value("network").toObject() == configured && modified.value("listen").toBool(),
          "Capture the applied Forza settings and listener in a snapshot");
    check(!QSettings().contains("forza/profiles"), "Runtime edits must leave the saved profile alone");
    check(page.loadSnapshot({}) && !listening && !toggle->isChecked() && port->value() == 5310,
          "Restore listener and connection defaults");
    check(page.loadSnapshot(modified) && listening && toggle->isChecked()
          && host->text() == "::1" && port->value() == 5311
          && liveEffects.value("road_haptics_simulation").toBool()
          && liveEffects.value("engine_haptics_frequency_scale").toInt() == 75
          && liveEffects.value("engine_haptics_simulation").toBool(), "Reload the saved snapshot");
    auto invalid = modified;
    invalid.insert("network", QJsonObject{{"udp_host", "invalid"}});
    check(!page.loadSnapshot(invalid) && page.snapshot() == modified && host->text() == "::1",
          "Reject an invalid snapshot without changing the saved working state");

    const auto snapshot = qEnvironmentVariable("RUSTSENSE_TEST_FORZA_SNAPSHOT");
    if (!snapshot.isEmpty()) {
        host->setText("127.0.0.1");
        QMetaObject::invokeMethod(host, "editingFinished", Qt::DirectConnection);
        port->setValue(5310);
        page.updateStatus(true, false);
        page.resize(830, 590);
        bar->setValue(0);
        QApplication::processEvents();
        check(page.grab().save(snapshot), "Write the optional Forza layout snapshot");
    }
}

void checkProfileDrag()
{
    DashboardButton button("Save");
    check(button.cursor().shape() == Qt::PointingHandCursor, "Use a hand over an available button");
    button.setEnabled(false);
    check(button.cursor().shape() == Qt::ArrowCursor, "Use the default cursor over a disabled button");

    QWidget shell;
    shell.setAttribute(Qt::WA_DontShowOnScreen);
    shell.setStyleSheet(dashboard::theme());
    ProfileList list;
    list.setParent(&shell);
    list.addProfile("Default");
    list.addProfile("Racing");
    list.addProfile("Evening");
    auto *layout = new QVBoxLayout(&shell);
    layout->addWidget(&list);
    shell.resize(400, 180);
    shell.show();
    QApplication::processEvents();
    QPoint moved{-1, -1};
    list.reordered = [&](int from, int to) { moved = QPoint(from, to); };
    auto *viewport = list.viewport();
    const auto mouse = [&](QEvent::Type type, QPoint position, Qt::MouseButton button, Qt::MouseButtons held) {
        QMouseEvent event(type, position, viewport->mapToGlobal(position), button, held, Qt::NoModifier);
        QApplication::sendEvent(viewport, &event);
    };
    const QPoint grip(10, list.visualItemRect(list.item(0)).center().y());
    mouse(QEvent::MouseMove, grip, Qt::NoButton, Qt::NoButton);
    check(viewport->cursor().shape() == Qt::OpenHandCursor, "Show the grip cursor before dragging");
    mouse(QEvent::MouseButtonPress, grip, Qt::LeftButton, Qt::LeftButton);
    const QPoint outside(viewport->width() + 40, viewport->height() + 30);
    mouse(QEvent::MouseMove, outside, Qt::NoButton, Qt::LeftButton);
    check(viewport->cursor().shape() == Qt::ClosedHandCursor, "Keep the grip while dragging past the list");
    mouse(QEvent::MouseButtonRelease, outside, Qt::LeftButton, Qt::NoButton);
    check(moved == QPoint(0, 2) && list.item(2)->text() == "Default",
          "Dropping past the bottom of the list moves the profile to the end");

    const QPoint title(120, list.visualItemRect(list.item(0)).center().y());
    mouse(QEvent::MouseButtonPress, title, Qt::LeftButton, Qt::LeftButton);
    mouse(QEvent::MouseMove, outside, Qt::NoButton, Qt::LeftButton);
    mouse(QEvent::MouseButtonRelease, outside, Qt::LeftButton, Qt::NoButton);
    check(list.item(0)->text() == "Racing", "Start reordering from the grip only");

    for (int i = 0; i < 20; ++i)
        list.addProfile(QString("Profile %1").arg(i));
    QApplication::processEvents();
    const QPoint firstGrip(10, list.visualItemRect(list.item(0)).center().y());
    mouse(QEvent::MouseButtonPress, firstGrip, Qt::LeftButton, Qt::LeftButton);
    mouse(QEvent::MouseMove, outside, Qt::NoButton, Qt::LeftButton);
    QEventLoop scrollDelay;
    QTimer::singleShot(100, &scrollDelay, &QEventLoop::quit);
    scrollDelay.exec();
    check(list.verticalScrollBar()->value() > 0, "Scroll a long list while dragging beyond its edge");
    check(list.verticalScrollBar()->width() == 8,
          "Apply the shared slim scrollbar to the profile list even with its own item styling");
    QKeyEvent cancel(QEvent::KeyPress, Qt::Key_Escape, Qt::NoModifier);
    QApplication::sendEvent(&list, &cancel);
    mouse(QEvent::MouseButtonRelease, outside, Qt::LeftButton, Qt::NoButton);
    check(list.item(0)->text() == "Racing", "Cancel an active reorder with Escape");
}

} // namespace

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    app.setOrganizationName("RustSenseTests");
    app.setApplicationName("ForzaPreferences");
    const QTemporaryDir directory;
    check(directory.isValid(), "Create temporary settings directory");
    checkSavedSettings();
    checkRestoreDefaults();
    checkProfileChrome();
    checkProfileStore(directory);
    checkProfileDrag();
    checkPage(directory);
#ifdef Q_OS_WIN
    const QString device = R"(HID\VID_054C&PID_0CE6\EXAMPLE)";
    const QString rule = QString("\r\n--dev-hide \"%1\"").arg(device.toLower());
    check(hidhide::visibility("--cloak-on\r\n--inv-off" + rule, device) == hidhide::Visibility::Hidden,
          "Report a device hidden with cloaking enabled");
    check(hidhide::visibility("--cloak-off\r\n--inv-off" + rule, device) == hidhide::Visibility::Visible,
          "A listed device is visible with cloaking disabled");
    check(hidhide::visibility("--cloak-on\r\n--inv-off", device) == hidhide::Visibility::Visible,
          "Cloaking leaves unlisted devices visible");
    check(hidhide::visibility("--cloak-on\r\n--inv-on" + rule, device) == hidhide::Visibility::AppSpecific,
          "Inverse visibility depends on the application");
    check(hidhide::visibility(rule, device) == hidhide::Visibility::Unknown,
          "Do not infer visibility from the device list alone");
#endif
}
