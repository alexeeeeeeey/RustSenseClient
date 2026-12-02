// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QJsonObject>

QJsonObject normalizeForzaSettings(const QJsonObject &settings, const QJsonObject &defaults);
QJsonObject migrateForzaSettings(const QJsonObject &legacy);
