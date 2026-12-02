// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QJsonObject>
#include <QJsonValue>
#include <QWidget>

#include <functional>

class QCheckBox;
class QLineEdit;
class QSpinBox;
class QLabel;
class QEvent;
class QVBoxLayout;

class ForzaPage final : public QWidget {
public:
    using Configure = std::function<QString(bool, const QJsonObject &, const QJsonObject &)>;
    using Preview = std::function<void(const QString &, const QJsonObject &)>;
    ForzaPage(QJsonObject defaults, Configure configure, Preview preview);

    void updateStatus(bool connected, QJsonValue receiving);
    void controllerConnected();
    QJsonObject snapshot() const { return settings; }
    QJsonObject defaultSettings() const;
    bool loadSnapshot(const QJsonObject &values);
    QString error() const;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    bool apply(bool enabled, const QJsonObject &settings);
    bool commit(const QJsonObject &next);
    void showSettings();
    QJsonValue setting(const QString &scope, const QString &key) const;
    bool edit(const QString &scope, const QString &key, const QJsonValue &value);
    QWidget *effectEditor(const QString &key, const QString &label, double minimum, double maximum, int decimals);

    Configure configure;
    Preview preview;
    QJsonObject defaults, settings;
    QLineEdit *host{};
    QSpinBox *port{};
    QVBoxLayout *groups{};
    QCheckBox *listen{};
    QLabel *status{}, *statusDot{}, *errorLabel{};
    bool connected{};
};
