// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include "dashboard.h"
#include "widgets.h"

#include <QApplication>
#include <QDialog>
#include <QKeyEvent>
#include <QListWidget>
#include <QMouseEvent>
#include <QPainter>
#include <QScrollBar>
#include <QTimer>

#include <functional>

class ProfileDeleteDialog final : public QDialog {
public:
    ProfileDeleteDialog(const QString &name, QWidget *parent)
        : QDialog(parent, Qt::Dialog | Qt::FramelessWindowHint)
    {
        setWindowTitle("Delete profile");
        setAttribute(Qt::WA_TranslucentBackground);
        setStyleSheet(dashboard::theme());
        setFixedWidth(420);

        auto *outer = new QVBoxLayout(this);
        outer->setContentsMargins(0, 0, 0, 0);
        auto *panel = new QWidget;
        panel->setProperty("role", "dialogPanel");
        outer->addWidget(panel);

        auto *layout = new QVBoxLayout(panel);
        layout->setContentsMargins(24, 20, 24, 20);
        layout->setSpacing(8);
        layout->addWidget(dashboard::label("Delete profile?", "dialogTitle"));
        auto *description = dashboard::label(QString("“%1” will be removed from your saved profiles.").arg(name), "muted");
        description->setTextFormat(Qt::PlainText);
        description->setWordWrap(true);
        layout->addWidget(description);
        layout->addSpacing(12);

        auto *actions = new QHBoxLayout;
        actions->setSpacing(8);
        actions->addStretch();
        auto *cancel = new DashboardButton("Cancel");
        auto *remove = new DashboardButton("Delete");
        cancel->setMinimumWidth(84);
        remove->setMinimumWidth(84);
        remove->setProperty("role", "danger");
        remove->setAutoDefault(false);
        cancel->setDefault(true);
        actions->addWidget(cancel);
        actions->addWidget(remove);
        layout->addLayout(actions);
        connect(cancel, &QPushButton::clicked, this, &QDialog::reject);
        connect(remove, &QPushButton::clicked, this, &QDialog::accept);
        cancel->setFocus();
    }
};

class ProfileList final : public QListWidget {
public:
    ProfileList()
    {
        setIconSize(QSize(16, 16));
        setMouseTracking(true);
        setVerticalScrollMode(ScrollPerPixel);
        autoScroll.setInterval(30);
        connect(&autoScroll, &QTimer::timeout, this, [this] {
            auto *bar = verticalScrollBar();
            bar->setValue(bar->value() + scrollStep);
            updateDropPosition(pointerY);
        });
        setStyleSheet(R"(
            QListWidget { background: #141417; border: 1px solid #303036; border-radius: 6px; outline: none; }
            QListWidget:focus { border-color: #60606a; }
            QListWidget::item { padding: 6px 0; }
            QListWidget::item:selected { background: #2b2b32; color: #f2f2f4; }
        )");
        QPixmap dots(32, 32);
        dots.setDevicePixelRatio(2);
        dots.fill(Qt::transparent);
        QPainter painter(&dots);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.setPen(Qt::NoPen);
        painter.setBrush(QColor("#93939f"));
        for (int y : {4, 8, 12}) {
            for (int x : {6, 10})
                painter.drawEllipse(QPointF(x, y), 1.15, 1.15);
        }
        painter.end();
        grip = QIcon(dots);
    }

    void addProfile(const QString &name)
    {
        auto *item = new QListWidgetItem(grip, name, this);
        item->setToolTip(name);
        item->setFlags(item->flags() & ~Qt::ItemIsDropEnabled);
    }

    std::function<void(int, int)> reordered;
    void setReorderingEnabled(bool enabled)
    {
        reorderingEnabled = enabled;
        if (!enabled)
            clearDrag();
    }

protected:
    void mousePressEvent(QMouseEvent *event) override
    {
        const auto position = event->position().toPoint();
        QListWidget::mousePressEvent(event);
        if (event->button() == Qt::LeftButton && overGrip(position)) {
            dragIndex = indexAt(position);
            pressPosition = position;
        }
        updateCursor(position);
    }

    void mouseMoveEvent(QMouseEvent *event) override
    {
        const auto position = event->position().toPoint();
        if (!(event->buttons() & Qt::LeftButton) && dragIndex.isValid())
            clearDrag();
        updateCursor(position);
        if (!dragIndex.isValid()) {
            QListWidget::mouseMoveEvent(event);
            return;
        }
        if (dropRow < 0 && (position - pressPosition).manhattanLength() < QApplication::startDragDistance())
            return;
        updateDropPosition(position.y());
    }

    void mouseReleaseEvent(QMouseEvent *event) override
    {
        QListWidget::mouseReleaseEvent(event);
        if (event->button() == Qt::LeftButton && dragIndex.isValid()) {
            const int from = dragIndex.row();
            if (dropRow >= 0)
                updateDropPosition(event->position().toPoint().y());
            const int insertion = dropRow;
            clearDrag();
            if (insertion >= 0 && insertion != from && insertion != from + 1
                && model()->moveRow({}, from, {}, insertion) && reordered)
                reordered(from, insertion > from ? insertion - 1 : insertion);
        }
        updateCursor(event->position().toPoint());
    }

    void keyPressEvent(QKeyEvent *event) override
    {
        if (event->key() == Qt::Key_Escape && dragIndex.isValid()) {
            clearDrag();
            updateCursor(viewport()->mapFromGlobal(QCursor::pos()));
            return;
        }
        QListWidget::keyPressEvent(event);
    }

    void paintEvent(QPaintEvent *event) override
    {
        QListWidget::paintEvent(event);
        if (dropRow < 0 || count() == 0)
            return;
        const int y = dropRow == count() ? visualItemRect(item(count() - 1)).bottom() + 1
                                        : visualItemRect(item(dropRow)).top();
        const int lineY = qBound(1, y, viewport()->height() - 2);
        QPainter painter(viewport());
        painter.setPen(QPen(QColor("#82a8d7"), 2));
        painter.drawLine(4, lineY, viewport()->width() - 5, lineY);
    }

private:
    bool overGrip(const QPoint &position) const
    {
        if (!reorderingEnabled || count() < 2 || !viewport()->rect().contains(position))
            return false;
        const auto index = indexAt(position);
        return index.isValid() && position.x() - visualRect(index).left() < 22;
    }

    void updateCursor(const QPoint &position)
    {
        auto shape = Qt::ArrowCursor;
        if (dragIndex.isValid())
            shape = Qt::ClosedHandCursor;
        else if (overGrip(position))
            shape = Qt::OpenHandCursor;
        else if (viewport()->rect().contains(position) && indexAt(position).isValid())
            shape = Qt::PointingHandCursor;
        viewport()->setCursor(shape);
    }

    void updateDropPosition(int y)
    {
        pointerY = y;
        const int height = viewport()->height();
        const int boundedY = qBound(0, y, height - 1);
        const auto target = indexAt(QPoint(viewport()->rect().center().x(), boundedY));
        dropRow = target.isValid() ? target.row() + (boundedY > visualRect(target).center().y()) : count();
        scrollStep = y < 12 ? -12 : (y >= height - 12 ? 12 : 0);
        const auto *bar = verticalScrollBar();
        if ((scrollStep < 0 && bar->value() > bar->minimum())
            || (scrollStep > 0 && bar->value() < bar->maximum())) {
            if (!autoScroll.isActive())
                autoScroll.start();
        } else {
            autoScroll.stop();
        }
        viewport()->update();
    }

    void clearDrag()
    {
        dragIndex = QPersistentModelIndex{};
        dropRow = -1;
        autoScroll.stop();
        viewport()->update();
    }

    QIcon grip;
    QPersistentModelIndex dragIndex;
    QPoint pressPosition;
    QTimer autoScroll;
    int dropRow{-1}, pointerY{}, scrollStep{};
    bool reorderingEnabled{true};
};
