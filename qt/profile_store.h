// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QJsonObject>
#include <QList>
#include <QString>

struct Profile {
    QString name;
    QJsonObject settings;
};

struct ProfileStore {
    static QJsonObject restoreDefaults(const QJsonObject &forza);

    QString directory;
    QList<Profile> profiles;

    QString load();
    QString save() const;
    bool exists() const;
    int indexOf(const QString &name) const;

private:
    QString filePath() const;
};
