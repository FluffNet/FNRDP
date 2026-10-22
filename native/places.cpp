// Typed Qt bindings only. Rust owns validation and session-entry management.
#include "places.h"
#include <KFilePlacesModel>
#include <QCoreApplication>
#include <QByteArray>
extern "C" {
struct PlacesApi {
    void *model;
    int (*count)(void *);
    const char *(*url)(void *, int);
    void (*add)(void *, const char *, const char *, const char *);
    void (*remove)(void *, int);
    int (*group)(void *, int);
};
int fnrdp_places_run(const PlacesApi *, int, char **);
}
static int count(void *model) { return static_cast<KFilePlacesModel *>(model)->rowCount(); }
static const char *url(void *model, int row) {
    auto *places = static_cast<KFilePlacesModel *>(model);
    static thread_local QByteArray value;
    value = places->url(places->index(row, 0)).toEncoded();
    return value.constData();
}
static void add(void *model, const char *text, const char *value, const char *icon) {
    static_cast<KFilePlacesModel *>(model)->addPlace(QString::fromUtf8(text), QUrl::fromEncoded(value), QString::fromUtf8(icon));
}
static void remove(void *model, int row) {
    auto *places = static_cast<KFilePlacesModel *>(model);
    places->removePlace(places->index(row, 0));
}
static int group(void *model, int row) {
    auto *places = static_cast<KFilePlacesModel *>(model);
    return places->groupType(places->index(row, 0));
}
int fnrdpPlacesMain(int argc, char **argv) {
    KFilePlacesModel model;
    const PlacesApi api{&model, count, url, add, remove, group};
    const int result = fnrdp_places_run(&api, argc, argv);
    QCoreApplication::sendPostedEvents();
    QCoreApplication::processEvents();
    return result;
}
