// SPDX-License-Identifier: GPL-3.0-only
#include "profile_store.h"

#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QSaveFile>

QJsonObject ProfileStore::restoreDefaults()
{
    const QJsonObject effects{
        {"enable_body_haptics", true},
        {"body_haptics_intensity", 0.6},
        {"enable_engine_haptics", true},
        {"engine_haptics_simulation", true},
        {"engine_haptics_frequency_scale", 100},
        {"engine_haptics_intensity", 0.9},
        {"engine_haptics_max_hz", 55},
        {"enable_grip_redline_haptics", true},
        {"redline_haptics_intensity", 1.6f},
        {"redline_haptics_hz", 67},
        {"enable_road_haptics", true},
        {"road_haptics_simulation", true},
        {"road_haptics_intensity", 1.6},
        {"road_haptics_max_hz", 90},
        {"enable_slip_haptics", true},
        {"tire_simulation", true},
        {"slip_haptics_intensity", 1},
        {"slip_haptics_hz", 82},
        {"enable_grip_gear_shift_haptics", true},
        {"transmission_simulation", true},
        {"gear_shift_haptics_intensity", 0.9},
        {"gear_shift_haptics_hz", 53},
        {"enable_brake_resistance", true},
        {"brake_max_level", 4},
        {"enable_tachometer_lightbar", true},
        {"tachometer_brightness", 1},
        {"enable_gear_player_leds", false},
        {"gear_leds_max_gear", 5},
    };
    const QJsonObject forza{
        {"listen", false},
        {"network", QJsonObject{{"udp_host", "127.0.0.1"}, {"udp_port", 20777}}},
        {"effects", effects},
    };
    const QJsonObject output{
        {"color", QJsonArray{255, 0, 251}},
        {"player_leds", 0},
        {"mute_led", 0},
        {"left_trigger", 0},
        {"right_trigger", 0},
    };
    const QJsonObject forwarding{{"rumble", true}, {"triggers", true}, {"lightbar", true},
                                 {"player_leds", true}, {"mute_led", true},
                                 {"game_haptics", true}, {"game_speaker", true}};
    return {{"forza", forza}, {"output", output}, {"forwarding", forwarding}, {"model", "ds"}};
}

QString ProfileStore::filePath() const
{
    return QDir(directory).filePath("profiles.json");
}

bool ProfileStore::exists() const
{
    return QFile::exists(filePath());
}

int ProfileStore::indexOf(const QString &name) const
{
    for (int i = 0; i < profiles.size(); ++i) {
        if (profiles.at(i).name.compare(name, Qt::CaseInsensitive) == 0)
            return i;
    }
    return -1;
}

QString ProfileStore::load()
{
    QFile file(filePath());
    if (!file.open(QIODevice::ReadOnly))
        return file.errorString();
    const auto data = QJsonDocument::fromJson(file.readAll()).object();
    const QString invalid = "Invalid RustSense profile file: " + file.fileName();
    const auto entries = data.value("profiles");
    if (data.value("version").toInt() != 1 || !entries.isArray())
        return invalid;

    ProfileStore loaded;
    for (const auto &entry : entries.toArray()) {
        const auto row = entry.toObject();
        const auto name = row.value("name").toString().trimmed();
        const auto settings = row.value("settings");
        if (name.isEmpty() || !settings.isObject() || loaded.indexOf(name) >= 0)
            return invalid;
        loaded.profiles.append({name, settings.toObject()});
    }
    profiles = std::move(loaded.profiles);
    return {};
}

QString ProfileStore::save() const
{
    if (!QDir().mkpath(directory))
        return "Cannot create profile directory: " + directory;
    QJsonArray entries;
    for (const auto &profile : profiles)
        entries.append(QJsonObject{{"name", profile.name}, {"settings", profile.settings}});
    const auto bytes = QJsonDocument(QJsonObject{{"version", 1}, {"profiles", entries}}).toJson();
    QSaveFile file(filePath());
    if (!file.open(QIODevice::WriteOnly) || file.write(bytes) != bytes.size() || !file.commit())
        return file.errorString();
    return {};
}
