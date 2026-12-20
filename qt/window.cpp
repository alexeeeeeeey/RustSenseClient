// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

QJsonObject call(Backend *backend, const QJsonObject &request)
{
    const auto bytes = QJsonDocument(request).toJson(QJsonDocument::Compact);
    const std::unique_ptr<char, decltype(&rs_free)> response(rs_call(backend, bytes.constData()), rs_free);
    return QJsonDocument::fromJson(QByteArray(response.get())).object();
}

Window::Window(bool integrations)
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

void Window::closeEvent(QCloseEvent *event)
{
    if (tray && QSystemTrayIcon::isSystemTrayAvailable()) {
        hideWindow();
        event->ignore();
    } else {
        QMainWindow::closeEvent(event);
    }
}

void Window::hideWindow()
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

void Window::restoreWindow()
{
    showNormal();
    raise();
    activateWindow();
    tray->hide();
}

void Window::setupTray()
{
    tray = new QSystemTrayIcon(this);
    connect(tray, &QSystemTrayIcon::activated, this, [this](auto reason) {
        if (reason == QSystemTrayIcon::DoubleClick)
            restoreWindow();
    });
    updateTray({});
}

void Window::updateTray(const QJsonValue &battery)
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

void Window::showMessage(const QString &text, int durationMs)
{
    message->setText(text);
    messageTimer.stop();
    if (!text.isEmpty())
        messageTimer.start(durationMs);
}

bool Window::run(const QJsonObject &request, QJsonValue *value)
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
