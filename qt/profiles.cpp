// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

QWidget *Window::buildProfileHeader()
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
            applyProfile(ProfileStore::restoreDefaults(forzaPage->defaultSettings()));
    });
    return card->parentWidget();
}

void Window::buildProfiles(QStackedWidget *pages)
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
    auto *report = new DashboardButton("Export diagnostics…");
    actions->addWidget(report);
    connect(report, &QPushButton::clicked, this, &Window::exportDiagnostics);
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

QJsonObject Window::profileSnapshot() const
{
    return {{"output", settings()}, {"model", virtualModel->currentData().toString()},
            {"forwarding", forwardingSettings()}, {"forza", forzaPage->snapshot()}};
}

bool Window::applyProfile(const QJsonObject &values)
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

void Window::initializeProfiles(bool useSavedProfiles)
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
        if (!applyProfile(profileStore.profiles.at(activeProfile).settings)) {
            const auto error = forzaPage->error();
            activeProfile = -1;
            applyProfile({});
            showMessage("Could not load profile. " + error, 12000);
        }
    } else {
        applyProfile({});
    }
    refreshProfiles(activeProfile);
    if (!profileLoadError.isEmpty())
        showMessage(profileLoadError, 12000);
}

void Window::refreshProfiles(int row)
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

void Window::updateProfileActions()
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

QString Window::profileName(const QString &title, const QString &initial, int ignore)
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

void Window::saveProfile(bool newProfile)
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

void Window::moveProfile(int from, int to)
{
    auto next = profileStore;
    next.profiles.move(from, to);
    const int index = next.indexOf(activeProfileName());
    if (!writeProfiles(std::move(next), index, to))
        refreshProfiles(from);
}

QString Window::activeProfileName() const
{
    return activeProfile >= 0 ? profileStore.profiles.at(activeProfile).name : QString{};
}

void Window::deleteProfile()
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

bool Window::saveProfileStore(const ProfileStore &next)
{
    const auto error = next.save();
    if (error.isEmpty())
        return true;
    showMessage(error);
    return false;
}

bool Window::writeProfiles(ProfileStore next, int index, int row)
{
    if (!saveProfileStore(next))
        return false;
    setProfileStore(std::move(next), index, row);
    return true;
}

void Window::setProfileStore(ProfileStore next, int index, int row)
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

void Window::chooseProfileDirectory()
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
