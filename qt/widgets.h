// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include <QCheckBox>
#include <QComboBox>
#include <QAbstractItemView>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>
#include <QPushButton>
#include <QStyledItemDelegate>

#include <functional>
#include <utility>

template<class Base>
class ClickControl : public Base {
public:
    template<class... Args>
    explicit ClickControl(Args &&...args) : Base(std::forward<Args>(args)...)
    {
        updateCursor();
    }

protected:
    void changeEvent(QEvent *event) override
    {
        Base::changeEvent(event);
        if (event->type() == QEvent::EnabledChange)
            updateCursor();
    }

private:
    void updateCursor()
    {
        this->setCursor(this->isEnabled() ? Qt::PointingHandCursor : Qt::ArrowCursor);
    }
};

using DashboardButton = ClickControl<QPushButton>;

class DashboardCombo final : public ClickControl<QComboBox> {
public:
    explicit DashboardCombo(QWidget *parent = nullptr) : ClickControl(parent)
    {
        setItemDelegate(new OptionDelegate(this));
        view()->setMouseTracking(true);
        view()->viewport()->setCursor(Qt::PointingHandCursor);
    }

protected:
    void paintEvent(QPaintEvent *event) override
    {
        QComboBox::paintEvent(event);
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.setPen(QPen(QColor(isEnabled() ? "#c4c4ce" : "#777780"), 1.5,
                            Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        const QPointF center(width() - 16, height() / 2.0);
        painter.drawPolyline(QPolygonF{center + QPointF(-4, -2), center + QPointF(0, 2),
                                       center + QPointF(4, -2)});
    }

private:
    class OptionDelegate final : public QStyledItemDelegate {
    public:
        explicit OptionDelegate(QComboBox *combo) : QStyledItemDelegate(combo), combo(combo) {}

        QSize sizeHint(const QStyleOptionViewItem &option, const QModelIndex &index) const override
        {
            const auto size = QStyledItemDelegate::sizeHint(option, index);
            return {size.width() + 40, qMax(36, size.height() + 8)};
        }

        void paint(QPainter *painter, const QStyleOptionViewItem &option, const QModelIndex &index) const override
        {
            QStyleOptionViewItem item(option);
            initStyleOption(&item, index);
            const bool enabled = item.state.testFlag(QStyle::State_Enabled);
            const bool current = index.row() == combo->currentIndex();
            const bool highlighted = enabled && (item.state & (QStyle::State_Selected | QStyle::State_MouseOver));
            const QRect row = item.rect.adjusted(0, 1, 0, -1);
            painter->save();
            painter->setClipRect(item.rect);
            painter->setRenderHint(QPainter::Antialiasing);
            if (highlighted || current) {
                painter->setPen(Qt::NoPen);
                painter->setBrush(QColor(highlighted ? "#2a2a32" : "#232934"));
                painter->drawRoundedRect(row, 6, 6);
            }
            const auto textRect = row.adjusted(10, 0, -30, 0);
            painter->setFont(item.font);
            painter->setPen(QColor(enabled ? "#eeeeef" : "#86868f"));
            painter->drawText(textRect, Qt::AlignLeft | Qt::AlignVCenter,
                              item.fontMetrics.elidedText(item.text, Qt::ElideRight, textRect.width()));
            if (current) {
                const QPointF center(row.right() - 13, row.center().y());
                painter->setPen(QPen(QColor("#a7bdd9"), 1.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
                painter->drawPolyline(QPolygonF{center + QPointF(-4, 0), center + QPointF(-1, 3),
                                               center + QPointF(4, -3)});
            }
            painter->restore();
        }

    private:
        QComboBox *combo;
    };
};

class FeedbackCheck final : public ClickControl<QCheckBox> {
public:
    explicit FeedbackCheck(const QString &label, QWidget *parent = nullptr)
        : ClickControl(label, parent)
    {
        setFixedHeight(44);
        setMouseTracking(true);
        setAttribute(Qt::WA_Hover);
    }

protected:
    bool hitButton(const QPoint &point) const override
    {
        return rect().contains(point);
    }

    void paintEvent(QPaintEvent *) override
    {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        const auto row = QRectF(rect()).adjusted(0.5, 0.5, -0.5, -0.5);
        const bool enabled = isEnabled();
        const bool focused = enabled && hasFocus();
        const bool hovered = enabled && underMouse();
        painter.setBrush(QColor(hovered ? "#1d1d22" : "#161619"));
        painter.setPen(QColor(focused ? "#92939f" : "#232328"));
        painter.drawRoundedRect(row, 7, 7);

        const bool checked = isChecked();
        const auto label = rect().adjusted(16, 0, -44, 0);
        painter.setPen(QColor(enabled ? "#e8e8ec" : "#86868f"));
        painter.drawText(label, Qt::AlignLeft | Qt::AlignVCenter, text());

        const QRectF box(width() - 34, (height() - 18) / 2.0, 18, 18);
        const QColor accent(enabled ? "#4b4b55" : "#28282f");
        painter.setBrush(checked ? accent : QColor("#111114"));
        painter.setPen(checked ? accent : QColor(enabled ? "#5b5b65" : "#3b3b44"));
        painter.drawRoundedRect(box, 4, 4);
        if (checked) {
            painter.setPen(QPen(QColor(enabled ? "#f4f4f6" : "#a1a1ab"), 1.8, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
            const QPointF center = box.center();
            painter.drawPolyline(QPolygonF{center + QPointF(-4, 0), center + QPointF(-1, 3),
                                           center + QPointF(4, -3)});
        }
    }
};

class LightbarPalette final : public QWidget {
public:
    explicit LightbarPalette(QWidget *parent = nullptr) : QWidget(parent)
    {
        setFixedHeight(132);
        setFocusPolicy(Qt::StrongFocus);
        setAccessibleName("Lightbar color palette");
        setToolTip("Drag in the field to set saturation and brightness, or on the strip to set hue");
        setCursor(Qt::CrossCursor);
    }

    void setColor(const QColor &color)
    {
        const int nextHue = color.hsvHue();
        if (nextHue >= 0)
            hue = nextHue;
        saturation = color.hsvSaturationF();
        brightness = color.valueF();
        update();
    }

    std::function<void(QColor)> commit;

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter paint(this);
        paint.setRenderHint(QPainter::Antialiasing);
        const auto field = colorField();
        QLinearGradient saturationGradient(field.topLeft(), field.topRight());
        saturationGradient.setColorAt(0, Qt::white);
        saturationGradient.setColorAt(1, QColor::fromHsv(hue, 255, 255));
        paint.fillRect(field, saturationGradient);
        QLinearGradient brightnessGradient(field.topLeft(), field.bottomLeft());
        brightnessGradient.setColorAt(0, QColor(0, 0, 0, 0));
        brightnessGradient.setColorAt(1, Qt::black);
        paint.fillRect(field, brightnessGradient);

        const auto strip = hueStrip();
        QLinearGradient hueGradient(strip.topLeft(), strip.bottomLeft());
        for (int step = 0; step <= 6; ++step)
            hueGradient.setColorAt(step / 6.0, QColor::fromHsv((step * 60) % 360, 255, 255));
        paint.fillRect(strip, hueGradient);
        const qreal hueY = strip.top() + hue / 359.0 * strip.height();
        paint.setPen(QPen(Qt::black, 4));
        paint.drawLine(QPointF(strip.left() - 1, hueY), QPointF(strip.right() + 1, hueY));
        paint.setPen(QPen(Qt::white, 2));
        paint.drawLine(QPointF(strip.left() - 1, hueY), QPointF(strip.right() + 1, hueY));

        const QPointF point(field.left() + saturation * field.width(),
                            field.top() + (1 - brightness) * field.height());
        paint.setPen(QPen(Qt::black, 3));
        paint.drawEllipse(point, 5, 5);
        paint.setPen(QPen(Qt::white, 1.5));
        paint.drawEllipse(point, 5, 5);
        if (hasFocus()) {
            paint.setPen(QColor("#b9b9c3"));
            paint.drawRect(field.adjusted(-2, -2, 2, 2));
        }
    }

    void mousePressEvent(QMouseEvent *event) override
    {
        if (event->button() != Qt::LeftButton)
            return;
        dragging = true;
        adjustingHue = hueStrip().adjusted(-4, -4, 4, 4).contains(event->position());
        setFocus();
        pick(event->position());
    }

    void mouseMoveEvent(QMouseEvent *event) override
    {
        if (dragging)
            pick(event->position());
    }

    void mouseReleaseEvent(QMouseEvent *event) override
    {
        if (event->button() != Qt::LeftButton || !dragging)
            return;
        dragging = false;
        pick(event->position());
        publish();
    }

    void keyPressEvent(QKeyEvent *event) override
    {
        switch (event->key()) {
        case Qt::Key_Left: saturation = qMax(0.0, saturation - 0.025); break;
        case Qt::Key_Right: saturation = qMin(1.0, saturation + 0.025); break;
        case Qt::Key_Up: brightness = qMin(1.0, brightness + 0.025); break;
        case Qt::Key_Down: brightness = qMax(0.0, brightness - 0.025); break;
        case Qt::Key_PageUp: hue = (hue + 10) % 360; break;
        case Qt::Key_PageDown: hue = (hue + 350) % 360; break;
        default: QWidget::keyPressEvent(event); return;
        }
        update();
        publish();
    }

private:
    QRectF colorField() const { return QRectF(6, 6, width() - 40, height() - 12); }
    QRectF hueStrip() const { return QRectF(width() - 24, 6, 18, height() - 12); }

    void pick(const QPointF &point)
    {
        const auto bounds = adjustingHue ? hueStrip() : colorField();
        const double y = qBound(0.0, (point.y() - bounds.top()) / bounds.height(), 1.0);
        if (adjustingHue) {
            hue = qRound(y * 359);
            // Make a hue selection visible when starting from white or black.
            if (saturation < 0.01 || brightness < 0.01)
                saturation = brightness = 1;
        } else {
            saturation = qBound(0.0, (point.x() - bounds.left()) / bounds.width(), 1.0);
            brightness = 1 - y;
        }
        update();
    }

    void publish()
    {
        if (commit)
            commit(QColor::fromHsvF(hue / 360.0, saturation, brightness).toRgb());
    }

    int hue = 0;
    double saturation = 1, brightness = 1;
    bool dragging = false, adjustingHue = false;
};
