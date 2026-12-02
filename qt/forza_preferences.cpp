// SPDX-License-Identifier: GPL-3.0-only
#include "forza_preferences.h"

namespace {

QJsonObject knownFields(QJsonObject defaults, const QJsonObject &source)
{
    for (auto entry = source.constBegin(); entry != source.constEnd(); ++entry) {
        if (defaults.value(entry.key()).type() == entry.value().type())
            defaults.insert(entry.key(), entry.value());
    }
    return defaults;
}

} // namespace

QJsonObject normalizeForzaSettings(const QJsonObject &settings, const QJsonObject &defaults)
{
    const auto source = settings.value("effects").toObject();
    auto effects = knownFields(defaults.value("profile").toObject(), source);
    // Older profiles used a 0–255 force scale and a separate switch for both triggers.
    const auto oldForce = source.value("brake_max_force");
    if (!source.value("brake_max_level").isDouble() && oldForce.isDouble()) {
        const auto force = oldForce.toDouble();
        effects.insert("brake_max_level", force <= 0.0 ? 0 : int(1.0 + qMin(force, 255.0) * 7.0 / 255.0));
    }
    if (!source.value("enable_trigger_feedback").toBool(true))
        effects.insert("enable_brake_resistance", false);
    return {{"effects", effects},
            {"network", knownFields(defaults.value("network").toObject(), settings.value("network").toObject())},
            {"listen", settings.value("listen").toBool()}};
}

QJsonObject migrateForzaSettings(const QJsonObject &legacy)
{
    const auto profiles = legacy.value("profiles").toObject();
    auto active = legacy.value("active_profile").toString();
    if (!profiles.contains(active) && !profiles.isEmpty())
        active = profiles.keys().first();
    return {{"network", legacy.value("globals").toObject()}, {"effects", profiles.value(active).toObject()}};
}
