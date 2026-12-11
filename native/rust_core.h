#pragma once
extern "C" int fnrdp_video_swap_interval();
extern "C" void fnrdp_gpu_presentation_available(bool);
// Private ABI: callers retain input storage during calls. Returned strings/bytes
// and opaque handles are owned by Rust and released with their matching function.
#include <cstddef>
#include <cstdint>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QUrl>
#include <QVariantMap>
extern "C" {
struct RustBytes { unsigned char *data; size_t length; };
char *fnrdp_boot();
char *fnrdp_localization_init(const char *);
char *fnrdp_translate(const char *);
char *fnrdp_wallet_call(const char *);
void fnrdp_cleanse(unsigned char *,size_t);
char *fnrdp_display_plan(const char *);
int32_t fnrdp_monitor_orientation(int32_t,int32_t,bool);
char *fnrdp_test_tools(const char *);
char *fnrdp_core(int operation, const char *input);
char *fnrdp_preflight(const char *input, bool (*cancelled)());
void fnrdp_string_free(char *value);
void fnrdp_bytes_free(RustBytes value);
RustBytes fnrdp_derive_key(const unsigned char *master, size_t length, const unsigned char *salt, size_t saltLength);
void *fnrdp_vault_new(const char *path);
void fnrdp_vault_free(void *vault);
char *fnrdp_vault_call(void *vault, const char *input);
char *fnrdp_monitors(const char *input);
void *fnrdp_state_new(const char *input);
void fnrdp_state_free(void *state);
char *fnrdp_state_call(void *state, const char *input);
void *fnrdp_credentials_new(const char *path);
void fnrdp_credentials_free(void *state);
char *fnrdp_credentials_call(void *state, const char *input);
RustBytes fnrdp_bitmap_file(const unsigned char *data, size_t length);
bool fnrdp_image_allowed(int32_t width, int32_t height, size_t length);
int fnrdp_connection_quality(int32_t latency);
char *fnrdp_decode_text(const unsigned char *data, size_t length);
RustBytes fnrdp_clipboard_text(const unsigned char *data, size_t length, bool toWindows);
RustBytes fnrdp_file_uris(const char *input, bool recursive);
bool fnrdp_file_limits(size_t length, size_t count);
void *fnrdp_aliases_new();
void fnrdp_aliases_free(void *aliases);
char *fnrdp_alias_create(void *aliases, const char *base, const char *runtime);
struct RustSessionUi {void (*event)(void *,const char *,const unsigned char *,size_t);};
struct RustPixels {RustBytes bytes; int32_t width,height,stride;};
void *fnrdp_session_new(const char *,const unsigned char *,size_t);
void fnrdp_session_free(void *);
void fnrdp_session_stop(void *);
bool fnrdp_session_stopped(void *);
int32_t fnrdp_session_certificate(void *,int32_t,int32_t);
bool fnrdp_session_frame(void *,bool);
void fnrdp_session_input(void *,const char *,const unsigned char *,size_t);
void fnrdp_session_layout(void *,const char *);
RustPixels fnrdp_session_pixels(void *);
struct RustImageRef {const unsigned char *data; void *owner; int32_t width,height,stride; uint64_t revision;};
void *fnrdp_session_snapshot(void *);
void fnrdp_snapshot_free(void *);
RustImageRef fnrdp_snapshot_region(void *,int32_t,int32_t,int32_t,int32_t,uint64_t);
RustImageRef fnrdp_snapshot_native_region(void *,int32_t,int32_t,int32_t,int32_t,uint64_t);
struct RustNativeTexture {uint32_t texture; void *owner;};
RustNativeTexture fnrdp_native_texture(void *);
void fnrdp_native_texture_free(void *);
void fnrdp_native_texture_cache_clear();
void fnrdp_image_ref_free(void *);
void fnrdp_image_presented(void *);
void fnrdp_session_run(void *,void *,const RustSessionUi *);
char *fnrdp_session_call(void *,const char *);
uint32_t fnrdp_native_scan(uint32_t);
void *fnrdp_input_new();
void fnrdp_input_free(void *);
char *fnrdp_input_event(void *,const char *);
char *fnrdp_surface_rect(const char *);
void fnrdp_session_shortcut(void *,const char *);
RustPixels fnrdp_image_decode(const unsigned char *,size_t,int);
RustBytes fnrdp_image_encode(const unsigned char *,size_t,int32_t,int32_t,int);
struct RustPoint { int32_t x, y; };
RustPoint fnrdp_map_coordinates(double sx, double sy, double sw, double sh, double tx, double ty, double tw, double th, double px, double py, int32_t fw, int32_t fh);
}
inline QVariantMap rustObject(char *value) {
    const auto result = QJsonDocument::fromJson(value ? QByteArray(value) : QByteArray()).object().toVariantMap();
    fnrdp_string_free(value);
    return result;
}
inline QVariantMap rustVault(void *vault, const QVariantMap &request) {
    auto bytes = QJsonDocument(QJsonObject::fromVariantMap(request)).toJson(QJsonDocument::Compact);
    auto result = rustObject(fnrdp_vault_call(vault, bytes.constData()));
    bytes.fill(0);
    return result;
}
inline QByteArray rustBytes(RustBytes value) {
    QByteArray bytes(reinterpret_cast<const char *>(value.data), qsizetype(value.length));
    fnrdp_bytes_free(value);
    return bytes;
}

inline QByteArray localFileUris(const QList<QUrl> &urls) {
    QJsonArray input;
    for(const auto &url:urls)input.append(QJsonObject{{"uri",QString::fromUtf8(url.toEncoded(QUrl::FullyEncoded))},{"path",url.toLocalFile()},{"authority",url.authority()},{"local",url.isLocalFile()}});
    const auto encoded=QJsonDocument(input).toJson(QJsonDocument::Compact);
    return rustBytes(fnrdp_file_uris(encoded.constData(),false));
}
