// SPDX-License-Identifier: GPL-3.0-only
#pragma once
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
#include <QLockFile>
#endif

extern "C" {
struct Backend;
Backend *rs_new();
void rs_delete(Backend *);
char *rs_call(Backend *, const char *);
void rs_free(char *);
}

QJsonObject call(Backend *backend, const QJsonObject &request);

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
    explicit Window(bool integrations);
protected:
    void closeEvent(QCloseEvent *event) override;
private:
    void hideWindow();
    void restoreWindow();
    void setupTray();
    void updateTray(const QJsonValue &battery);
    void discoverController();
    void connectSelected();
    void buildInput(QStackedWidget *pages);
    QWidget *buildProfileHeader();
    void buildProfiles(QStackedWidget *pages);
    void exportDiagnostics();
    QJsonObject profileSnapshot() const;
    bool applyProfile(const QJsonObject &values);
    void initializeProfiles(bool useSavedProfiles);
    void refreshProfiles(int row);
    void updateProfileActions();
    QString profileName(const QString &title, const QString &initial, int ignore = -1);
    void saveProfile(bool newProfile);
    void moveProfile(int from, int to);
    QString activeProfileName() const;
    void deleteProfile();
    bool saveProfileStore(const ProfileStore &next);
    bool writeProfiles(ProfileStore next, int index, int row);
    void setProfileStore(ProfileStore next, int index, int row);
    void chooseProfileDirectory();
    void buildLighting(QVBoxLayout *lighting);
    void buildOutput(QStackedWidget *pages);
    void buildVirtual(QStackedWidget *pages);
    QJsonObject forwardingSettings() const;
    void updateForwarding();
    void scan();
    void updateState();
    void updateControls();
    void updateVirtualStatus();
    void setPhysicalInputStatus(const QString &text);
    void setVirtualAttached(bool ready);
    void showMessage(const QString &text, int durationMs = 5000);
    bool run(const QJsonObject &request, QJsonValue *value = nullptr);
    void applyVirtualModel();
    void startVirtual();
    bool stopVirtual();
    void disconnectController();
    void loadSettings(const QJsonObject &data);
    QJsonObject settings() const;
    int selectedPlayerMask() const;
    void selectLightbarColor();
    void applyOutput();
#ifdef Q_OS_WIN
    void refreshPhysicalInput();
    bool hidHideCommand(const QStringList &args, QString *output = nullptr);
    bool registerHidHide(const QString &instance = {});
    void syncHidHide();
#endif
    void setManualVisibility(bool hidden);
    void hideAfterAttach();
    void releaseAutomaticHide();
    bool setHidden(bool enabled);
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
    QLockFile hideLock{QDir(QStandardPaths::writableLocation(QStandardPaths::TempLocation))
                           .filePath("RustSenseClient-HidHide.lock")};
    QString automaticallyHiddenDevice;
    bool rememberAutomaticHide(const QString &device);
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
