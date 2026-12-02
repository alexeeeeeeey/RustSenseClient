// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QColor>
#include <QFont>
#include <QHBoxLayout>
#include <QLabel>
#include <QPainter>
#include <QPalette>
#include <QVBoxLayout>
#include <QWidget>

namespace dashboard {

inline QLabel *label(const QString &text, const char *role)
{
    auto *widget = new QLabel(text);
    widget->setProperty("role", role);
    return widget;
}

inline QVBoxLayout *card(const QString &title)
{
    auto *panel = new QWidget;
    panel->setProperty("role", "card");
    auto *layout = new QVBoxLayout(panel);
    layout->setContentsMargins(20, 17, 20, 18);
    layout->setSpacing(12);
    layout->addWidget(label(title, "cardTitle"));
    return layout;
}

class StickPlot final : public QWidget {
public:
    explicit StickPlot(QWidget *parent = nullptr) : QWidget(parent)
    {
        setMinimumHeight(105);
        setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
    }

    void setPosition(int x, int y, bool live)
    {
        if (x == position.x() && y == position.y() && live == active)
            return;
        position = {x, y};
        active = live;
        update();
    }

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter paint(this);
        paint.setRenderHint(QPainter::Antialiasing);
        const QPointF center(width() / 2.0, height() / 2.0);
        const double radius = qMin(width(), height()) / 2.0 - 10;
        const QColor accent(active ? "#868694" : "#5c5c66");

        paint.setBrush(QColor("#0c0c0f"));
        paint.setPen(QPen(QColor("#42424b"), 1));
        paint.drawEllipse(center, radius, radius);
        paint.setBrush(Qt::NoBrush);
        paint.setPen(QPen(QColor("#282830"), 1, Qt::DashLine));
        paint.drawEllipse(center, radius * 0.51, radius * 0.51);
        paint.drawLine(center - QPointF(radius, 0), center + QPointF(radius, 0));
        paint.drawLine(center - QPointF(0, radius), center + QPointF(0, radius));

        QPointF offset = (QPointF(position) - QPointF(128, 128)) / 128.0;
        const double length = QLineF(QPointF(), offset).length();
        if (length > 1)
            offset /= length;
        const auto cursor = center + (active ? offset * (radius - 7) : QPointF{});
        paint.setPen(QPen(accent, 1.5));
        paint.drawLine(center, cursor);
        paint.setBrush(accent);
        paint.drawEllipse(cursor, 5.0, 5.0);
    }

private:
    QPoint position{128, 128};
    bool active = false;
};

inline QPalette graphitePalette()
{
    QPalette palette;
    palette.setColor(QPalette::Window, QColor("#0a0a0c"));
    palette.setColor(QPalette::WindowText, QColor("#e8e8ec"));
    palette.setColor(QPalette::Base, QColor("#111114"));
    palette.setColor(QPalette::AlternateBase, QColor("#17171b"));
    palette.setColor(QPalette::Text, QColor("#e8e8ec"));
    palette.setColor(QPalette::Button, QColor("#161619"));
    palette.setColor(QPalette::ButtonText, QColor("#eeeeef"));
    palette.setColor(QPalette::Highlight, QColor("#3a3a42"));
    palette.setColor(QPalette::HighlightedText, QColor("#f4f4f6"));
    palette.setColor(QPalette::ToolTipBase, QColor("#17171b"));
    palette.setColor(QPalette::ToolTipText, QColor("#e8e8ec"));
    palette.setColor(QPalette::Disabled, QPalette::Text, QColor("#86868f"));
    palette.setColor(QPalette::Disabled, QPalette::ButtonText, QColor("#86868f"));
    return palette;
}

inline QString theme()
{
    return QString::fromLatin1(R"QSS(
        QWidget#shell { background: #0a0a0c; color: #e8e8ec; }
        QWidget { color: #e8e8ec; font-size: 15px; }
        QWidget#rail { background: #0d0d10; border-right: 1px solid #232329; }
        QWidget[role="card"] { background: #111114; border: 1px solid #292930; border-radius: 14px; }
        QLabel { background: transparent; }
        QLabel[role="brand"] { font-size: 23px; font-weight: 600; color: #f1f1f3; }
        QLabel[role="title"] { font-size: 29px; font-weight: 600; color: #f4f4f6; }
        QLabel[role="cardTitle"] { font-size: 16px; font-weight: 600; color: #f1f1f3; }
        QWidget[role="dialogPanel"] { background: #17171b; border: 1px solid #383841; border-radius: 14px; }
        QLabel[role="dialogTitle"] { font-size: 20px; font-weight: 600; color: #f4f4f6; }
        QLabel[role="muted"] { color: #b1b1bb; }
        QLabel[role="settingHelp"] {
            color: #a4a8b5; border: 1px solid #494d58; border-radius: 8px;
            font-size: 11px; font-weight: 600;
        }
        QLabel[role="settingHelp"]:hover { color: #e8e8ec; border-color: #838b9f; background: #232630; }
        QLabel[role="status"] { background: #151519; color: #e1e1e6; border: 1px solid #34343c; border-radius: 8px; padding: 7px 12px; font-weight: 600; }
        QLabel[role="footer"] { color: #adadb6; }
        QLabel[role="numeric"] { color: #c0c0cb; font-family: monospace; }
        QPushButton, QComboBox, QAbstractSpinBox, QLineEdit {
            background: #161619; border: 1px solid #35353d; border-radius: 8px;
            min-height: 21px; padding: 6px 12px; color: #eeeeef;
        }
        QPushButton:hover, QComboBox:hover, QAbstractSpinBox:hover { background: #202025; border-color: #53535e; }
        QPushButton:focus, QComboBox:focus, QAbstractSpinBox:focus, QLineEdit:focus { border: 1px solid #92939f; }
        QPushButton:pressed { background: #29292f; }
        QPushButton:disabled, QComboBox:disabled, QAbstractSpinBox:disabled { background: #121215; color: #86868f; border-color: #28282e; }
        QPushButton[role="primary"] { background: #242429; color: #f4f4f6; border-color: #60606a; font-weight: 600; }
        QPushButton[role="primary"]:hover { background: #37373e; }
        QPushButton[role="primary"]:disabled { background: #1d1d22; color: #b5b5bf; border-color: #1d1d22; }
        QPushButton[role="danger"] { background: #672e3a; color: #fff1f3; border-color: #995461; font-weight: 600; }
        QPushButton[role="danger"]:hover { background: #793846; }
        QPushButton[role="danger"]:pressed { background: #542633; }
        QPushButton[role="nav"] { text-align: left; padding: 9px 12px; background: transparent; border-color: transparent; color: #b3b3bc; }
        QPushButton[role="nav"]:hover { background: #16161b; color: #ededf0; }
        QPushButton[role="nav"]:checked { background: #1c1c21; border-color: #45454f; color: #eeeeef; font-weight: 600; }
        QPushButton[role="nav"]:focus { border-color: #868694; }
        QPushButton[role="led"] { padding: 4px; min-height: 24px; color: #b8b8c1; }
        QPushButton[role="led"]:!checked:hover, QPushButton[role="led"]:!checked:focus { background: #202025; border-color: #35353d; }
        QPushButton[role="led"]:checked { color: #eeeeef; background: #222227; border-color: #868694; font-weight: 600; }
        QComboBox { padding-right: 32px; }
        QComboBox::drop-down { width: 32px; border: none; }
        QComboBox::down-arrow { image: none; width: 0; height: 0; }
        QCheckBox { spacing: 8px; }
        QCheckBox:disabled { color: #86868f; }
        QSlider:horizontal { min-height: 28px; }
        QSlider::groove:horizontal { height: 4px; background: #35353d; border-radius: 2px; }
        QSlider::sub-page:horizontal { background: #6589b5; border-radius: 2px; }
        QSlider::handle:horizontal { width: 12px; margin: -4px 0; background: #a7bdd9; border-radius: 6px; }
        QSlider::handle:horizontal:hover, QSlider::handle:horizontal:focus { background: #cfdef2; }
        QSlider::handle:horizontal:pressed { background: #f0f5ff; }
        QLineEdit[role="sliderValue"] { padding: 3px 8px; }
        QMenu { background: #151519; color: #eeeeef; border: 1px solid #35353d; padding: 4px; }
        QMenu::item { padding: 7px 16px; }
        QMenu::item:selected { background: #28282e; }
        QComboBox QAbstractItemView {
            background: #17171b; color: #eeeeef; border: 1px solid #383841;
            border-radius: 8px; padding: 4px; outline: none;
        }
        QScrollBar { background: #17171b; border-radius: 4px; }
        QScrollBar:vertical { width: 8px; margin: 2px 0; }
        QScrollBar:horizontal { height: 8px; margin: 0 2px; }
        QScrollBar::handle { background: #43444e; border-radius: 4px; }
        QScrollBar::handle:vertical { min-height: 32px; }
        QScrollBar::handle:horizontal { min-width: 32px; }
        QScrollBar::handle:hover { background: #5b5d69; }
        QScrollBar::handle:pressed { background: #737681; }
        QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height: 0; border: none; }
        QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal { width: 0; border: none; }
        QScrollBar::add-page, QScrollBar::sub-page { background: transparent; }
        QAbstractScrollArea::corner { background: #17171b; }
        QProgressBar { background: #0c0c0f; border: 1px solid #303037; border-radius: 7px; min-height: 13px; color: #f4f4f6; text-align: center; }
        QProgressBar::chunk { background: #787885; border-radius: 6px; }
    )QSS");
}

}
