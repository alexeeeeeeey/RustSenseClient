// SPDX-License-Identifier: GPL-3.0-only
#include "window.h"

int main(int argc, char **argv)
{
#ifdef Q_OS_WIN
    // Let Windows manage focus for the tray menu while the main window is hidden.
    if (qEnvironmentVariableIsEmpty("QT_QPA_PLATFORM"))
        qputenv("QT_QPA_PLATFORM", "windows:menus=native");
#endif
#ifdef Q_OS_LINUX
    if (argc == 3 && QByteArray(argv[1]) == "--attach-linux") {
        const std::unique_ptr<Backend, decltype(&rs_delete)> backend(rs_new(), rs_delete);
        const auto result = call(backend.get(), {{"op", "attach-linux"}, {"port", QByteArray(argv[2]).toInt()}});
        if (result.contains("error")) {
            QTextStream(stderr) << result.value("error").toString() << Qt::endl;
            return 1;
        }
        QTextStream(stdout) << "Attached to VHCI port " << result.value("value").toInt() << Qt::endl;
        return 0;
    }
#endif
    QApplication app(argc, argv);
    QCoreApplication::setOrganizationName("RustSense");
    QCoreApplication::setApplicationName("RustSenseClient");
    app.setStyle("Fusion");
    app.setPalette(dashboard::graphitePalette());
    QFont font = app.font();
#ifdef Q_OS_WIN
    font.setFamily("Segoe UI");
    font.setHintingPreference(QFont::PreferFullHinting);
#else
    const auto fontId = QFontDatabase::addApplicationFont(":/InstrumentSans.ttf");
    const auto fontFamilies = QFontDatabase::applicationFontFamilies(fontId);
    if (!fontFamilies.isEmpty())
        font.setFamily(fontFamilies.first());
#endif
    font.setPixelSize(15);
    app.setFont(font);
    const bool smokeTest = app.arguments().contains("--smoke-test");
    Window window(!smokeTest);
    window.show();
    if (smokeTest)
        QTimer::singleShot(150, &app, &QApplication::quit);
    return app.exec();
}
