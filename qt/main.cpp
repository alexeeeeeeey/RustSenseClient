// SPDX-License-Identifier: GPL-3.0-only
#include "dashboard.h"
#include "forza_page.h"
#include "forza_preferences.h"
#include "profile_list.h"
#include "profile_store.h"
#include "widgets.h"

#include <QApplication>
#include <QButtonGroup>
#include <QCheckBox>
#include <QCloseEvent>
#include <QComboBox>
#include <QCoreApplication>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QFormLayout>
#include <QGridLayout>
#include <QFontDatabase>
#include <QPixmap>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QInputDialog>
#include <QMessageBox>
#include <QLineEdit>
#include <QMenu>
#include <QMainWindow>
#include <QProcess>
#include <QProgressBar>
#include <QPushButton>
#include <QScrollArea>
#include <QSettings>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QStandardPaths>
#include <QSystemTrayIcon>
#include <QStackedWidget>
#include <QTextStream>
#include <QTimer>
#include <QVBoxLayout>

#include <algorithm>
#include <array>
#include <bitset>
#include <memory>

#ifdef Q_OS_WIN
#include "hidhide.h"
#endif

extern "C" {
struct Backend;
Backend *rs_new();
void rs_delete(Backend *);
char *rs_call(Backend *, const char *);
void rs_free(char *);
}

static QJsonObject call(Backend *backend, const QJsonObject &request)
{
    const auto bytes = QJsonDocument(request).toJson(QJsonDocument::Compact);
    const std::unique_ptr<char, decltype(&rs_free)> response(rs_call(backend, bytes.constData()), rs_free);
    return QJsonDocument::fromJson(QByteArray(response.get())).object();
}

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

class Window final : public QMainWindow {
    enum class FeedbackSupport { All, SonyLightbar, DualSense, BluetoothAudio };
    struct FeedbackOption {
        const char *key;
        const char *label;
        FeedbackSupport support;
        const char *description;
    };
    static constexpr std::array<FeedbackOption, 7> feedbackOptions{{
        {"rumble", "Vibration", FeedbackSupport::All, ""},
        {"triggers", "Adaptive triggers", FeedbackSupport::DualSense, ""},
        {"lightbar", "Lightbar", FeedbackSupport::SonyLightbar, ""},
        {"player_leds", "Player LED", FeedbackSupport::DualSense, ""},
        {"mute_led", "Microphone LED", FeedbackSupport::DualSense, ""},
        {"game_haptics", "Game HD haptics", FeedbackSupport::BluetoothAudio,
         "Send channels 3 and 4 to the left and right actuators over Bluetooth"},
        {"game_speaker", "Controller speaker", FeedbackSupport::BluetoothAudio,
         "Send channels 1 and 2 to the built-in speaker over Bluetooth"},
    }};

public:
    explicit Window(bool integrations)
    {
        setWindowTitle("RustSense Client");
        resize(1060, 700);
        setMinimumSize(900, 630);
        auto *body = new QWidget;
        body->setObjectName("shell");
        body->setStyleSheet(dashboard::theme());
        auto *shell = new QHBoxLayout(body);
        shell->setContentsMargins(0, 0, 0, 0);
        shell->setSpacing(0);

        auto *rail = new QWidget;
        rail->setObjectName("rail");
        rail->setFixedWidth(195);
        auto *navigation = new QVBoxLayout(rail);
        navigation->setContentsMargins(16, 24, 16, 18);
        navigation->setSpacing(7);
        navigation->addWidget(dashboard::label("RustSense", "brand"));
        navigation->addSpacing(20);
        shell->addWidget(rail);

        auto *workspace = new QWidget;
        auto *layout = new QVBoxLayout(workspace);
        layout->setContentsMargins(25, 21, 25, 14);
        layout->setSpacing(14);
        auto *heading = new QHBoxLayout;
        pageTitle = dashboard::label("Input monitor", "title");
        connectionStatus = dashboard::label("Disconnected", "status");
        heading->addWidget(pageTitle, 1);
        heading->addWidget(connectionStatus, 0, Qt::AlignVCenter);
        layout->addLayout(heading);

        auto *deviceCard = dashboard::card("Physical controller");
        auto *deviceRow = new QHBoxLayout;
        devices = new DashboardCombo;
        devices->setAccessibleName("Physical controller");
        devices->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
        auto *refresh = new DashboardButton("Refresh");
        connectButton = new DashboardButton("Connect");
        connectButton->setProperty("role", "primary");
        deviceRow->addWidget(devices, 1);
        deviceRow->addWidget(refresh);
        deviceRow->addWidget(connectButton);
        deviceCard->addLayout(deviceRow);
        details = dashboard::label("Select a DualSense controller", "muted");
        deviceCard->addWidget(details);
        auto *deviceHeader = deviceCard->parentWidget();
        auto *profileHeader = buildProfileHeader();
        layout->addWidget(deviceHeader);
        layout->addWidget(profileHeader);
        profileHeader->hide();

        auto *pages = new QStackedWidget;
        layout->addWidget(pages, 1);
        buildInput(pages);
        buildProfiles(pages);
        buildOutput(pages);
        buildVirtual(pages);
        const auto forzaDefaults = call(backend.get(), {{"op", "forza-defaults"}}).value("value").toObject();
        forzaPage = new ForzaPage(forzaDefaults,
            [this](bool enabled, const QJsonObject &network, const QJsonObject &profile) {
                return call(backend.get(), {{"op", "forza"}, {"enabled", enabled},
                    {"network", network}, {"profile", profile}}).value("error").toString();
            },
            [this](const QString &effect, const QJsonObject &profile) {
                if (run({{"op", "forza-preview"}, {"effect", effect}, {"profile", profile}}))
                    showMessage("Testing Forza effect", 1600);
            });
        pages->addWidget(forzaPage);
        const QStringList titles{"Input monitor", "Profiles", "Lighting & effects", "Virtual controller", "Forza"};
        auto *navButtons = new QButtonGroup(this);
        for (int index = 0; index < titles.size(); ++index) {
            auto *button = new DashboardButton(QString(titles.at(index)).replace("&", "&&"));
            button->setProperty("role", "nav");
            button->setCheckable(true);
            navButtons->addButton(button, index);
            navigation->addWidget(button);
        }
        navButtons->button(0)->setChecked(true);
        connect(navButtons, &QButtonGroup::idClicked, this, [this, pages, deviceHeader, profileHeader, titles](int index) {
            deviceHeader->setVisible(index == 0);
            profileHeader->setVisible(index != 0);
            pages->setCurrentIndex(index);
            pageTitle->setText(titles.at(index));
#ifdef Q_OS_WIN
            refreshPhysicalInput();
#endif
        });
        navigation->addStretch(1);
        message = dashboard::label({}, "footer");
        message->setWordWrap(true);
        message->setMinimumHeight(22);
        messageTimer.setSingleShot(true);
        connect(&messageTimer, &QTimer::timeout, message, &QLabel::clear);
        layout->addWidget(message);
        shell->addWidget(workspace, 1);
        setCentralWidget(body);

        connect(refresh, &QPushButton::clicked, this, [this] { discoverController(); });
        connect(connectButton, &QPushButton::clicked, this, [this] {
            if (connected) {
                manualDisconnect = true;
                disconnectController();
            } else {
                manualDisconnect = false;
                connectSelected();
            }
        });
        connect(devices, &QComboBox::currentIndexChanged, this, [this] { updateControls(); });
        connect(&poll, &QTimer::timeout, this, [this] { updateState(); });
        connect(&rescan, &QTimer::timeout, this, [this] {
            if (!connected)
                discoverController();
        });
        connect(&rumbleStop, &QTimer::timeout, this, [this] {
            if (connected)
                run({{"op", "rumble"}, {"strength", 0}});
        });
        rumbleStop.setSingleShot(true);
        initializeProfiles(integrations);
        if (integrations)
            setupTray();
        updateControls();
        poll.start(33);
        if (integrations) {
            connect(qApp, &QCoreApplication::aboutToQuit, this, [this] { releaseAutomaticHide(); });
#ifdef Q_OS_WIN
            connect(qApp, &QGuiApplication::applicationStateChanged, this, [this](Qt::ApplicationState state) {
                if (state == Qt::ApplicationActive)
                    refreshPhysicalInput();
            });
            hidHideRetry.setSingleShot(true);
            hidHideRetry.setInterval(2000);
            connect(&hidHideRetry, &QTimer::timeout, this, [this] { syncHidHide(); });
#endif
            QTimer::singleShot(0, this, [this] {
#ifdef Q_OS_WIN
                syncHidHide();
#endif
                discoverController();
                rescan.start(2000);
            });
        }
    }

protected:
    void closeEvent(QCloseEvent *event) override
    {
        if (tray && QSystemTrayIcon::isSystemTrayAvailable()) {
            hideWindow();
            event->ignore();
        } else {
            QMainWindow::closeEvent(event);
        }
    }

private:
    void hideWindow()
    {
        if (!tray->isVisible()) {
            // Qt 6.8 drops the Windows native menu when the tray icon is hidden.
            if (auto *previous = tray->contextMenu()) {
                tray->setContextMenu(nullptr);
                previous->deleteLater();
            }
            auto *menu = new QMenu(this);
            menu->addAction("Open RustSense", this, &Window::restoreWindow);
            menu->addAction("Quit RustSense", qApp, &QApplication::quit);
            tray->setContextMenu(menu);
        }
        tray->show();
        QWidget::hide();
    }

    void restoreWindow()
    {
        showNormal();
        raise();
        activateWindow();
        tray->hide();
    }

    void setupTray()
    {
        tray = new QSystemTrayIcon(this);
        connect(tray, &QSystemTrayIcon::activated, this, [this](auto reason) {
            if (reason == QSystemTrayIcon::DoubleClick)
                restoreWindow();
        });
        updateTray({});
    }

    void updateTray(const QJsonValue &battery)
    {
        if (!tray)
            return;
        const auto text = battery.isDouble() ? QString::number(battery.toInt()) : QString("--");
        if (text == trayBattery)
            return;
        trayBattery = text;
        QPixmap icon(64, 64);
        icon.fill(Qt::transparent);
        QPainter paint(&icon);
        paint.setRenderHint(QPainter::Antialiasing);
        paint.setPen(Qt::NoPen);
        paint.setBrush(QColor("#19191d"));
        paint.drawRoundedRect(QRectF(1, 1, 62, 62), 10, 10);
        QFont font = qApp->font();
        font.setBold(true);
        font.setPixelSize(text.size() == 3 ? 30 : 39);
        paint.setFont(font);
        paint.setPen(QColor("#ffffff"));
        paint.drawText(icon.rect(), Qt::AlignCenter, text);
        paint.end();
        tray->setIcon(QIcon(icon));
        const QString status = battery.isDouble()
            ? QString("DualSense battery %1%").arg(text) : QString("Battery unavailable");
        tray->setToolTip("RustSense · " + status);
    }

    void discoverController()
    {
        scan();
        if (!connected && !manualDisconnect)
            connectSelected();
    }

    void connectSelected()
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

    void buildInput(QStackedWidget *pages)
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

    QWidget *buildProfileHeader()
    {
        auto *card = dashboard::card("Profiles");
        auto *row = new QHBoxLayout;
        profileCombo = new DashboardCombo;
        profileCombo->setAccessibleName("Active profile");
        profileCombo->setPlaceholderText("No profile selected");
        saveProfileButton = new DashboardButton("Save");
        saveProfileButton->setProperty("role", "primary");
        saveAsProfileButton = new DashboardButton("Save As…");
        row->addWidget(profileCombo, 1);
        row->addWidget(saveProfileButton);
        row->addWidget(saveAsProfileButton);
        card->addLayout(row);

        auto *restore = new DashboardButton("Restore all defaults…");
        card->addWidget(restore, 0, Qt::AlignLeft);
        connect(profileCombo, &QComboBox::activated, this, [this](int index) {
            const auto &profile = profileStore.profiles.at(index);
            if (applyProfile(profile.settings)) {
                activeProfile = index;
                QSettings().setValue("profiles/active", profile.name);
                profileList->setCurrentRow(index);
                updateProfileActions();
            } else {
                const QSignalBlocker blocker(profileCombo);
                profileCombo->setCurrentIndex(activeProfile);
            }
            profileCombo->setToolTip(profileCombo->currentText());
        });
        connect(saveProfileButton, &QPushButton::clicked, this, [this] { saveProfile(false); });
        connect(saveAsProfileButton, &QPushButton::clicked, this, [this] { saveProfile(true); });
        connect(restore, &QPushButton::clicked, this, [this] {
            if (QMessageBox::question(this, "Restore all defaults",
                    "Restore default settings?",
                    QMessageBox::Yes | QMessageBox::Cancel, QMessageBox::Cancel) == QMessageBox::Yes)
                applyProfile(ProfileStore::restoreDefaults());
        });
        return card->parentWidget();
    }

    void buildProfiles(QStackedWidget *pages)
    {
        auto *page = new QWidget;
        auto *layout = new QVBoxLayout(page);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->setSpacing(14);

        auto *storage = dashboard::card("Storage folder");
        auto *storageRow = new QHBoxLayout;
        profileDirectory = new QLineEdit;
        profileDirectory->setReadOnly(true);
        profileDirectory->setAccessibleName("Profile storage folder");
        auto *browse = new DashboardButton("Choose folder…");
        storageRow->addWidget(profileDirectory, 1);
        storageRow->addWidget(browse);
        storage->addLayout(storageRow);
        layout->addWidget(storage->parentWidget());

        auto *order = dashboard::card("Profile order");
        profileList = new ProfileList;
        profileList->setAccessibleName("Profile order");
        order->addWidget(profileList, 1);
        auto *actions = new QHBoxLayout;
        renameProfileButton = new DashboardButton("Rename…");
        deleteProfileButton = new DashboardButton("Delete…");
        actions->addWidget(renameProfileButton);
        actions->addStretch();
        actions->addWidget(deleteProfileButton);
        order->addLayout(actions);
        layout->addWidget(order->parentWidget(), 1);
        pages->addWidget(page);

        connect(profileList, &QListWidget::currentRowChanged, this, [this] { updateProfileActions(); });
        connect(browse, &QPushButton::clicked, this, [this] { chooseProfileDirectory(); });
        connect(deleteProfileButton, &QPushButton::clicked, this, [this] { deleteProfile(); });
        connect(renameProfileButton, &QPushButton::clicked, this, [this] {
            const int row = profileList->currentRow();
            auto next = profileStore;
            const auto name = profileName("Rename profile", next.profiles.at(row).name, row);
            if (!name.isEmpty() && name != next.profiles.at(row).name) {
                next.profiles[row].name = name;
                writeProfiles(std::move(next), activeProfile, row);
            }
        });
        profileList->reordered = [this](int from, int to) { moveProfile(from, to); };
    }

    QJsonObject profileSnapshot() const
    {
        return {{"output", settings()}, {"model", virtualModel->currentData().toString()},
                {"forwarding", forwardingSettings()}, {"forza", forzaPage->snapshot()}};
    }

    bool applyProfile(const QJsonObject &values)
    {
        if (!forzaPage->loadSnapshot(values.value("forza").toObject())) {
            showMessage(forzaPage->error());
            return false;
        }
        showMessage({});
        loadSettings(values.value("output").toObject());
        const auto forwarding = values.value("forwarding").toObject();
        for (std::size_t index = 0; index < feedbackOptions.size(); ++index) {
            auto *option = forwardingOptions[index];
            const QSignalBlocker blocker(option);
            option->setChecked(forwarding.value(feedbackOptions[index].key).toBool(true));
        }
        updateForwarding();
        applyOutput();
        {
            const QSignalBlocker blocker(virtualModel);
            const int modelIndex = virtualModel->findData(values.value("model").toString());
            virtualModel->setCurrentIndex(modelIndex >= 0 ? modelIndex : virtualModel->findData("ds"));
        }
        applyVirtualModel();
        return true;
    }

    void initializeProfiles(bool useSavedProfiles)
    {
        const QSettings saved;
        profileStore.directory = saved.value("profiles/directory",
            QDir(QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation)).filePath("profiles")).toString();
        const bool hasSavedProfiles = useSavedProfiles && profileStore.exists();
        if (hasSavedProfiles)
            profileLoadError = profileStore.load();
        if (!hasSavedProfiles || !profileLoadError.isEmpty()) {
            QJsonObject initial;
            if (useSavedProfiles) {
                QJsonObject forwarding;
                for (const auto &option : feedbackOptions)
                    forwarding.insert(option.key, saved.value(QString("forwarding/") + option.key, true).toBool());
                initial = {{"output", QJsonDocument::fromJson(saved.value("output").toByteArray()).object()},
                           {"forwarding", forwarding},
                           {"forza", migrateForzaSettings(QJsonDocument::fromJson(saved.value("forza/profiles").toByteArray()).object())}};
            }
            if (!applyProfile(initial)) {
                const auto error = forzaPage->error();
                initial.remove("forza");
                applyProfile(initial);
                showMessage(error, 12000);
            }
            profileStore.profiles.append({"Default", profileSnapshot()});
            activeProfile = 0;
        } else if (!profileStore.profiles.isEmpty()) {
            activeProfile = qMax(0, profileStore.indexOf(saved.value("profiles/active").toString()));
            applyProfile(profileStore.profiles.at(activeProfile).settings);
        } else {
            applyProfile({});
        }
        refreshProfiles(activeProfile);
        if (!profileLoadError.isEmpty())
            showMessage(profileLoadError, 12000);
    }

    void refreshProfiles(int row)
    {
        const QSignalBlocker blockCombo(profileCombo), blockList(profileList);
        profileCombo->clear();
        profileList->clear();
        for (const auto &profile : profileStore.profiles) {
            profileCombo->addItem(profile.name);
            profileList->addProfile(profile.name);
        }
        profileCombo->setCurrentIndex(activeProfile);
        profileCombo->setToolTip(profileCombo->currentText());
        profileList->setCurrentRow(row);
        const auto path = QDir::toNativeSeparators(profileStore.directory);
        profileDirectory->setText(path);
        profileDirectory->setCursorPosition(0);
        profileDirectory->setToolTip(path);
        updateProfileActions();
    }

    void updateProfileActions()
    {
        const bool writable = profileLoadError.isEmpty();
        const int row = profileList->currentRow();
        profileCombo->setEnabled(!profileStore.profiles.isEmpty());
        saveProfileButton->setEnabled(writable && activeProfile >= 0);
        saveAsProfileButton->setEnabled(writable);
        renameProfileButton->setEnabled(writable && row >= 0);
        deleteProfileButton->setEnabled(writable && row >= 0);
        profileList->setReorderingEnabled(writable);
    }

    QString profileName(const QString &title, const QString &initial, int ignore = -1)
    {
        bool ok = false;
        const auto name = QInputDialog::getText(this, title, "Profile name", QLineEdit::Normal, initial, &ok).trimmed();
        if (!ok)
            return {};
        const int existing = profileStore.indexOf(name);
        if (name.isEmpty() || (existing >= 0 && existing != ignore)) {
            QMessageBox::information(this, title, "Enter a unique profile name.");
            return {};
        }
        return name;
    }

    void saveProfile(bool newProfile)
    {
        auto next = profileStore;
        int index = activeProfile;
        if (newProfile) {
            const auto name = profileName("Save profile as", {});
            if (name.isEmpty())
                return;
            index = next.profiles.size();
            next.profiles.append({name, {}});
        }
        if (index < 0)
            return;
        next.profiles[index].settings = profileSnapshot();
        if (writeProfiles(std::move(next), index, index))
            showMessage("Profile saved");
    }

    void moveProfile(int from, int to)
    {
        auto next = profileStore;
        next.profiles.move(from, to);
        const int index = next.indexOf(activeProfileName());
        if (!writeProfiles(std::move(next), index, to))
            refreshProfiles(from);
    }

    QString activeProfileName() const
    {
        return activeProfile >= 0 ? profileStore.profiles.at(activeProfile).name : QString{};
    }

    void deleteProfile()
    {
        const int row = profileList->currentRow();
        if (row < 0)
            return;
        ProfileDeleteDialog confirm(profileStore.profiles.at(row).name, this);
        if (confirm.exec() != QDialog::Accepted)
            return;

        auto next = profileStore;
        next.profiles.removeAt(row);
        if (!saveProfileStore(next))
            return;

        const int selection = qMin(row, int(next.profiles.size()) - 1);
        int index = next.indexOf(activeProfileName());
        if (row == activeProfile && selection >= 0 && applyProfile(next.profiles.at(selection).settings))
            index = selection;
        setProfileStore(std::move(next), index, selection);
    }

    bool saveProfileStore(const ProfileStore &next)
    {
        const auto error = next.save();
        if (error.isEmpty())
            return true;
        showMessage(error);
        return false;
    }

    bool writeProfiles(ProfileStore next, int index, int row)
    {
        if (!saveProfileStore(next))
            return false;
        setProfileStore(std::move(next), index, row);
        return true;
    }

    void setProfileStore(ProfileStore next, int index, int row)
    {
        profileStore = std::move(next);
        profileLoadError.clear();
        activeProfile = index;
        QSettings saved;
        if (index >= 0)
            saved.setValue("profiles/active", activeProfileName());
        else
            saved.remove("profiles/active");
        saved.setValue("profiles/directory", profileStore.directory);
        refreshProfiles(row);
    }

    void chooseProfileDirectory()
    {
        const auto path = QFileDialog::getExistingDirectory(this, "Choose profile folder", profileStore.directory);
        if (path.isEmpty() || QDir(path) == QDir(profileStore.directory))
            return;
        auto next = profileStore;
        next.directory = path;
        if (!next.exists()) {
            writeProfiles(std::move(next), activeProfile, profileList->currentRow());
            return;
        }
        const auto error = next.load();
        if (!error.isEmpty()) {
            showMessage(error, 12000);
            return;
        }
        const int index = next.profiles.isEmpty() ? -1 : qMax(0, next.indexOf(activeProfileName()));
        if (index < 0 || applyProfile(next.profiles.at(index).settings))
            setProfileStore(std::move(next), index, index);
    }

    void buildLighting(QVBoxLayout *lighting)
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

    void buildOutput(QStackedWidget *pages)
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

    void buildVirtual(QStackedWidget *pages)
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

    QJsonObject forwardingSettings() const
    {
        QJsonObject channels;
        for (std::size_t index = 0; index < feedbackOptions.size(); ++index)
            channels.insert(feedbackOptions[index].key, forwardingOptions[index]->isChecked());
        return channels;
    }

    void updateForwarding()
    {
        run({{"op", "forwarding"}, {"channels", forwardingSettings()}, {"settings", settings()}});
    }

    void scan()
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

    void updateState()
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

    void updateControls()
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

    void updateVirtualStatus()
    {
        if (attached)
            virtualStatus->setText("Attached to the OS");
        else if (running)
            virtualStatus->setText(QString("Listening on 127.0.0.1:%1").arg(usbIpPort));
        else
            virtualStatus->setText("Stopped");
    }

    void setPhysicalInputStatus(const QString &text)
    {
        if (physicalInputStatus->text() != text)
            physicalInputStatus->setText(text);
    }

    void setVirtualAttached(bool ready)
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
#ifdef Q_OS_WIN
        hidHideApplied = false;
#endif
        releaseAutomaticHide();
#ifdef Q_OS_WIN
        refreshPhysicalInput();
#endif
    }

    void showMessage(const QString &text, int durationMs = 5000)
    {
        message->setText(text);
        messageTimer.stop();
        if (!text.isEmpty())
            messageTimer.start(durationMs);
    }

    bool run(const QJsonObject &request, QJsonValue *value = nullptr)
    {
        const auto response = call(backend.get(), request);
        if (response.contains("error")) {
            showMessage(response.value("error").toString());
            return false;
        }
        if (value)
            *value = response.value("value");
        return true;
    }

    void applyVirtualModel()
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

    void startVirtual()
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

    bool stopVirtual()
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

    void disconnectController()
    {
        rumbleStop.stop();
        stopVirtual();
        run({{"op", "close"}});
        connected = false;
        details->setText("Select a DualSense controller");
        scan();
        updateControls();
    }

    void loadSettings(const QJsonObject &data)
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

    QJsonObject settings() const
    {
        return {{"color", QJsonArray{color.red(), color.green(), color.blue()}},
                {"player_leds", selectedPlayerMask()}, {"mute_led", mute->currentIndex()},
                {"left_trigger", l2->value()}, {"right_trigger", r2->value()}};
    }

    int selectedPlayerMask() const
    {
        for (auto *option : playerPatterns->buttons()) {
            if (option->isChecked())
                return playerPatterns->id(option);
        }
        return 0;
    }

    void selectLightbarColor()
    {
        colorValue->setText(color.name().toUpper());
        palette->setColor(color);
    }

    void applyOutput()
    {
        if (connected)
            run({{"op", "apply"}, {"settings", settings()}});
    }

#ifdef Q_OS_WIN
    void refreshPhysicalInput()
    {
        if (!connected || !physicalInputStatus->isVisible())
            return;

        const auto tool = hidhide::executable();
        if (tool.isEmpty()) {
            setPhysicalInputStatus("Unknown · HidHide unavailable");
            return;
        }
        const auto device = call(backend.get(), {{"op", "physical-id"}}).value("value").toString();
        if (device.isEmpty()) {
            setPhysicalInputStatus("Unknown");
            return;
        }
        const auto result = hidhide::run(tool, {"--cloak-state", "--inv-state", "--dev-list"});
        if (result.status != hidhide::CommandStatus::Success) {
            setPhysicalInputStatus(result.status == hidhide::CommandStatus::Busy ? "Unknown · HidHide busy" : "Unknown");
            return;
        }
        switch (hidhide::visibility(result.text, device)) {
        case hidhide::Visibility::Visible: setPhysicalInputStatus("Visible"); break;
        case hidhide::Visibility::Hidden: setPhysicalInputStatus("Hidden"); break;
        case hidhide::Visibility::AppSpecific: setPhysicalInputStatus("Depends on the app"); break;
        case hidhide::Visibility::Unknown: setPhysicalInputStatus("Unknown"); break;
        }
    }

    bool hidHideCommand(const QStringList &args, QString *output = nullptr)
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

    bool registerHidHide(const QString &instance = {})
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

    void syncHidHide()
    {
        if (!hidhide::executable().isEmpty() && (hidHideRegistered || registerHidHide())) {
            if (!attached)
                releaseAutomaticHide();
            else if (hideOnAttach)
                hideAfterAttach();
        }
        refreshPhysicalInput();
    }
#endif

    void setManualVisibility(bool hidden)
    {
        const bool changed = setHidden(hidden);
#ifdef Q_OS_WIN
        refreshPhysicalInput();
#endif
        if (!changed)
            return;
        hideOnAttach = false;
#ifdef Q_OS_WIN
        automaticallyHiddenDevice.clear();
#else
        automaticallyGrabbed = false;
#endif
    }

    void hideAfterAttach()
    {
#ifdef Q_OS_WIN
        if (hidhide::executable().isEmpty() || hidHideApplied || !automaticallyHiddenDevice.isEmpty())
            return;
        QJsonValue value;
        QString devices;
        if (!run({{"op", "hide"}, {"enabled", true}}, &value)
            || !hidHideCommand({"--dev-list"}, &devices))
            return;
        const auto instance = value.toString();
        const bool wasHidden = devices.contains(QString("\"%1\"").arg(instance), Qt::CaseInsensitive);
        if (registerHidHide(instance)) {
            hidHideApplied = true;
            if (!wasHidden)
                automaticallyHiddenDevice = instance;
            showMessage("Physical input hidden");
        }
#else
        automaticallyGrabbed = setHidden(true);
#endif
    }

    void releaseAutomaticHide()
    {
#ifdef Q_OS_WIN
        if (!automaticallyHiddenDevice.isEmpty()
            && hidHideCommand({"--dev-unhide", automaticallyHiddenDevice}))
            automaticallyHiddenDevice.clear();
#else
        if (automaticallyGrabbed && setHidden(false))
            automaticallyGrabbed = false;
#endif
    }

    bool setHidden(bool enabled)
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

    std::unique_ptr<Backend, decltype(&rs_delete)> backend{rs_new(), rs_delete};
    QComboBox *devices{}, *mute{}, *virtualModel{};
    QPushButton *connectButton{}, *virtualButton{}, *hide{}, *unhide{}, *hapticsButton{}, *rumbleButton{};
    QSpinBox *l2{}, *r2{};
    QLabel *details{}, *message{}, *buttons{}, *touch{}, *virtualStatus{}, *physicalInputStatus{};
    QLabel *pageTitle{}, *connectionStatus{};
    static constexpr std::array<int, 5> playerMasks{0x04, 0x0a, 0x15, 0x1b, 0x1f};
    QButtonGroup *playerPatterns{};
    LightbarPalette *palette{};
    QLineEdit *colorValue{};
    std::array<QCheckBox *, feedbackOptions.size()> forwardingOptions{};
    ForzaPage *forzaPage{};
    ProfileStore profileStore;
    QString profileLoadError;
    int activeProfile{-1};
    QComboBox *profileCombo{};
    ProfileList *profileList{};
    QLineEdit *profileDirectory{};
    QPushButton *saveProfileButton{}, *saveAsProfileButton{}, *renameProfileButton{}, *deleteProfileButton{};
    QSystemTrayIcon *tray{};
    QString trayBattery;
    std::array<dashboard::StickPlot *, 2> plots{};
    std::array<QProgressBar *, 2> triggerMeters{};
    std::array<QLabel *, 2> values{};
    std::array<QLabel *, 6> motionValues{};
    QTimer poll, rescan, rumbleStop, messageTimer;
    QProcess attach;
#ifdef Q_OS_WIN
    QString automaticallyHiddenDevice;
    QTimer hidHideRetry;
    bool hidHideRegistered{}, hidHideApplied{};
#else
    bool automaticallyGrabbed{};
#endif
    bool hideOnAttach{true};
    QJsonObject activeDevice;
    QColor color{0, 85, 255};
    QString lastError, usbIpPort, usbIpBus, runningModel;
    bool connected{}, running{}, attached{}, manualDisconnect{};
};

int main(int argc, char **argv)
{
#ifdef Q_OS_WIN
    // Let Windows manage focus for the tray menu while the main window is hidden.
    if (qEnvironmentVariableIsEmpty("QT_QPA_PLATFORM"))
        qputenv("QT_QPA_PLATFORM", "windows:menus=native");
#endif
#ifdef Q_OS_LINUX
    if (argc == 3 && QByteArray(argv[1]) == "--attach-linux") {
        const std::unique_ptr<Backend, decltype(&rs_delete)> backend(rs_new(), rs_delete);
        const auto result = call(backend.get(), {{"op", "attach-linux"}, {"port", QByteArray(argv[2]).toInt()}});
        if (result.contains("error")) {
            QTextStream(stderr) << result.value("error").toString() << Qt::endl;
            return 1;
        }
        QTextStream(stdout) << "Attached to VHCI port " << result.value("value").toInt() << Qt::endl;
        return 0;
    }
#endif
    QApplication app(argc, argv);
    QCoreApplication::setOrganizationName("RustSense");
    QCoreApplication::setApplicationName("RustSenseClient");
    app.setStyle("Fusion");
    app.setPalette(dashboard::graphitePalette());
    QFont font = app.font();
#ifdef Q_OS_WIN
    font.setFamily("Segoe UI");
    font.setHintingPreference(QFont::PreferFullHinting);
#else
    const auto fontId = QFontDatabase::addApplicationFont(":/InstrumentSans.ttf");
    const auto fontFamilies = QFontDatabase::applicationFontFamilies(fontId);
    if (!fontFamilies.isEmpty())
        font.setFamily(fontFamilies.first());
#endif
    font.setPixelSize(15);
    app.setFont(font);
    const bool smokeTest = app.arguments().contains("--smoke-test");
    Window window(!smokeTest);
    window.show();
    if (smokeTest)
        QTimer::singleShot(150, &app, &QApplication::quit);
    return app.exec();
}
