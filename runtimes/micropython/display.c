#include "device.h"

static WeirdDisplayInfo info(mp_obj_t self) {
    WeirdDisplayInfo result = weird_display_info(weird_handle(self, &weird_display_type));
    weird_check(result.status);
    return result;
}
static mp_obj_t size(mp_obj_t self) {
    WeirdDisplayInfo d = info(self);
    mp_obj_t items[] = {mp_obj_new_int_from_uint(d.width), mp_obj_new_int_from_uint(d.height)};
    return mp_obj_new_tuple(2, items);
}
static MP_DEFINE_CONST_FUN_OBJ_1(size_obj, size);
static mp_obj_t width(mp_obj_t self) { return mp_obj_new_int_from_uint(info(self).width); }
static MP_DEFINE_CONST_FUN_OBJ_1(width_obj, width);
static mp_obj_t height(mp_obj_t self) { return mp_obj_new_int_from_uint(info(self).height); }
static MP_DEFINE_CONST_FUN_OBJ_1(height_obj, height);
static uint16_t color(mp_obj_t value) {
    mp_int_t c = mp_obj_get_int(value);
    if (c < 0 || c > UINT16_MAX) mp_raise_ValueError(MP_ERROR_TEXT("invalid RGB565 color"));
    return c;
}
static mp_obj_t fill(mp_obj_t self, mp_obj_t value) {
    uint16_t c = color(value);
    WeirdDisplayInfo d = info(self);
    weird_check(weird_display_fill_rect(weird_handle(self, &weird_display_type), 0, 0, d.width, d.height, c));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_2(fill_obj, fill);
static mp_obj_t fill_rect(size_t count, const mp_obj_t *args) {
    (void)count;
    mp_int_t x = mp_obj_get_int(args[1]), y = mp_obj_get_int(args[2]);
    mp_int_t w = mp_obj_get_int(args[3]), h = mp_obj_get_int(args[4]);
    if (w < 0 || h < 0) mp_raise_ValueError(MP_ERROR_TEXT("negative rectangle size"));
    uint16_t c = color(args[5]);
    weird_check(weird_display_fill_rect(weird_handle(args[0], &weird_display_type), x, y, w, h, c));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(fill_rect_obj, 6, 6, fill_rect);
// Python owns the buffer, including FrameBuffer's reference to its backing
// bytearray. Rust copies it before returning; no Python buffer becomes scanout.
static mp_obj_t blit_buffer(size_t count, const mp_obj_t *args) {
    uint32_t handle = weird_handle(args[0], &weird_display_type);
    mp_buffer_info_t buffer;
    mp_get_buffer_raise(args[1], &buffer, MP_BUFFER_READ);
    mp_int_t x = mp_obj_get_int(args[2]), y = mp_obj_get_int(args[3]);
    mp_int_t w = mp_obj_get_int(args[4]), h = mp_obj_get_int(args[5]);
    mp_int_t stride = count == 7 ? mp_obj_get_int(args[6]) : w;
    if (w <= 0 || h <= 0 || stride < w || w > UINT32_MAX || h > UINT32_MAX ||
        stride > UINT32_MAX || buffer.len > UINT32_MAX || x < INT32_MIN || x > INT32_MAX ||
        y < INT32_MIN || y > INT32_MAX) mp_raise_ValueError(MP_ERROR_TEXT("invalid RGB565 buffer geometry"));
    uint32_t status = weird_display_blit_rgb565(handle, x, y, w, h, stride, buffer.buf, buffer.len);
    if (status == WEIRD_INVALID_ARGUMENT) mp_raise_ValueError(MP_ERROR_TEXT("RGB565 buffer is too small"));
    weird_check(status);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(blit_buffer_obj, 6, 7, blit_buffer);
static mp_obj_t show(mp_obj_t self) {
    weird_check(weird_display_present(weird_handle(self, &weird_display_type)));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(show_obj, show);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_size), MP_ROM_PTR(&size_obj)},
    {MP_ROM_QSTR(MP_QSTR_width), MP_ROM_PTR(&width_obj)},
    {MP_ROM_QSTR(MP_QSTR_height), MP_ROM_PTR(&height_obj)},
    {MP_ROM_QSTR(MP_QSTR_fill), MP_ROM_PTR(&fill_obj)},
    {MP_ROM_QSTR(MP_QSTR_fill_rect), MP_ROM_PTR(&fill_rect_obj)},
    {MP_ROM_QSTR(MP_QSTR_blit_buffer), MP_ROM_PTR(&blit_buffer_obj)},
    {MP_ROM_QSTR(MP_QSTR_show), MP_ROM_PTR(&show_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_display_type, MP_QSTR_Display, MP_TYPE_FLAG_NONE,
    make_new, weird_device_make_new,
    locals_dict, &methods_dict);

static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_display)},
    {MP_ROM_QSTR(MP_QSTR_Display), MP_ROM_PTR(&weird_display_type)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_display_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
