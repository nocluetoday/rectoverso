// The Rust reading engine, as Swift sees it. The other side is src/ios.rs.
#include <CoreGraphics/CoreGraphics.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct RvBook RvBook;
typedef struct RvEngine RvEngine;
typedef struct { size_t sec, page; bool ok; } RvLoc;
typedef struct { size_t sec; uint32_t off, len; bool ok; } RvPos;
typedef struct { const char *font; double size, leading; bool justify; int32_t theme; bool system_dark; double w, h, scale, top, bottom; } RvStyle;

void rv_string_free(char *);
RvBook *rv_open(const char *path, char **error);
void rv_book_free(RvBook *);
char *rv_title(const RvBook *);
char *rv_author(const RvBook *);
bool rv_fixed(const RvBook *);
bool rv_rtl(const RvBook *);
size_t rv_sections(const RvBook *);
CGImageRef rv_cover(const RvBook *, double px) CF_RETURNS_RETAINED;
size_t rv_toc_count(const RvBook *);
char *rv_toc(const RvBook *, size_t i, size_t *depth);

RvEngine *rv_engine(const RvBook *, const RvStyle *);
void rv_engine_free(RvEngine *);
void rv_theme(int32_t theme, bool system_dark, double out[6]);
RvLoc rv_locate(const RvEngine *, size_t sec, uint32_t off);
RvLoc rv_next(const RvEngine *, RvLoc);
RvLoc rv_prev(const RvEngine *, RvLoc);
RvLoc rv_at_progress(const RvEngine *, double);
uint32_t rv_off(const RvEngine *, RvLoc);
double rv_progress(const RvEngine *, RvLoc);
char *rv_page_text(const RvEngine *, RvLoc);
CGImageRef rv_shot(const RvEngine *, RvLoc, int32_t side, RvPos hit) CF_RETURNS_RETAINED;
RvPos rv_toc_pos(const RvBook *, const RvEngine *, size_t i);
ptrdiff_t rv_chapter(const RvBook *, const RvEngine *, RvLoc);
RvPos rv_find(const RvEngine *, const char *query, size_t sec, uint32_t off, bool forward);
bool rv_link(const RvEngine *, RvLoc, double x, double y, RvPos *pos, char **url);
