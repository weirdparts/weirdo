// Standard MicroPython block protocol over the configured Rust-owned partition.
#include "device.h"
#include "py/mperrno.h"

static void check(uint32_t status) {
    if (status != WEIRD_OK) mp_raise_OSError(status == WEIRD_INVALID_ARGUMENT ? MP_EINVAL : MP_EIO);
}
static mp_obj_t io_result(uint32_t status) {
    // Upstream block protocol returns a negative errno. Do not dispatch Python
    // events or raise from a hardware error inside an active LittleFS operation.
    return MP_OBJ_NEW_SMALL_INT(status == WEIRD_OK ? 0 : status == WEIRD_INVALID_ARGUMENT ? -MP_EINVAL : -MP_EIO);
}
static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    (void)args;
    mp_arg_check_num(n_args, n_kw, 0, 0, false);
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = weird_storage_open();
    if (opened.status == WEIRD_OK) self->handle = opened.value;
    if (opened.status == WEIRD_NOT_SUPPORTED) mp_raise_OSError(MP_ENODEV);
    if (opened.status == WEIRD_BUSY) mp_raise_OSError(MP_EBUSY);
    check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t transfer(size_t n_args, const mp_obj_t *args, bool write) {
    uint32_t handle = weird_handle(args[0], &weird_storage_type);
    mp_int_t block = mp_obj_get_int(args[1]);
    mp_int_t offset = n_args == 4 ? mp_obj_get_int(args[3]) : 0;
    mp_buffer_info_t buf;
    mp_get_buffer_raise(args[2], &buf, write ? MP_BUFFER_READ : MP_BUFFER_WRITE);
    WeirdResult count = weird_storage_blocks(handle);
    check(count.status);
    uint64_t capacity = (uint64_t)count.value * WEIRD_STORAGE_BLOCK_SIZE;
    if (block < 0 || offset < 0 || offset >= WEIRD_STORAGE_BLOCK_SIZE || (uint64_t)block > count.value) mp_raise_OSError(MP_EINVAL);
    uint64_t address = (uint64_t)block * WEIRD_STORAGE_BLOCK_SIZE + offset;
    if (address > capacity || buf.len > capacity - address) mp_raise_OSError(MP_EINVAL);
    // The simple protocol erases complete blocks. Extended writes rely on the
    // filesystem's explicit ioctl(6) erase; never erase during partial writes.
    if (write && n_args == 3) {
        if (buf.len % WEIRD_STORAGE_BLOCK_SIZE != 0) mp_raise_OSError(MP_EINVAL);
        for (size_t i = 0; i < buf.len / WEIRD_STORAGE_BLOCK_SIZE; ++i) {
            uint32_t status = weird_storage_erase(handle, block + i);
            if (status != WEIRD_OK) return io_result(status);
        }
    }
    for (size_t done = 0; done < buf.len;) {
        size_t length = buf.len - done;
        if (length > WEIRD_MAX_TRANSFER) length = WEIRD_MAX_TRANSFER;
        uint8_t *data = (uint8_t *)buf.buf + done;
        uint32_t status = write ? weird_storage_program(handle, address + done, data, length)
                               : weird_storage_read(handle, address + done, data, length);
        if (status != WEIRD_OK) return io_result(status);
        done += length;
    }
    return MP_OBJ_NEW_SMALL_INT(0);
}
static mp_obj_t readblocks(size_t n, const mp_obj_t *a) { return transfer(n, a, false); }
static mp_obj_t writeblocks(size_t n, const mp_obj_t *a) { return transfer(n, a, true); }
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(readblocks_obj, 3, 4, readblocks);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(writeblocks_obj, 3, 4, writeblocks);
static mp_obj_t ioctl(mp_obj_t self, mp_obj_t cmd, mp_obj_t arg) {
    uint32_t handle = weird_handle(self, &weird_storage_type);
    WeirdResult count = weird_storage_blocks(handle);
    check(count.status);
    switch (mp_obj_get_int(cmd)) {
        case 1: case 2: case 3: return MP_OBJ_NEW_SMALL_INT(0); // synchronous init/deinit/sync
        case 4: return mp_obj_new_int_from_uint(count.value);
        case 5: return MP_OBJ_NEW_SMALL_INT(WEIRD_STORAGE_BLOCK_SIZE);
        case 6: {
            mp_int_t block = mp_obj_get_int(arg);
            if (block < 0 || (mp_uint_t)block >= count.value) mp_raise_OSError(MP_EINVAL);
            return io_result(weird_storage_erase(handle, block));
        }
        default: return mp_const_none;
    }
}
static MP_DEFINE_CONST_FUN_OBJ_3(ioctl_obj, ioctl);
static const mp_rom_map_elem_t locals[] = {
    {MP_ROM_QSTR(MP_QSTR_readblocks), MP_ROM_PTR(&readblocks_obj)},
    {MP_ROM_QSTR(MP_QSTR_writeblocks), MP_ROM_PTR(&writeblocks_obj)},
    {MP_ROM_QSTR(MP_QSTR_ioctl), MP_ROM_PTR(&ioctl_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(locals_dict, locals);
MP_DEFINE_CONST_OBJ_TYPE(weird_storage_type, MP_QSTR_Flash, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &locals_dict);
static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_storage)},
    {MP_ROM_QSTR(MP_QSTR_Flash), MP_ROM_PTR(&weird_storage_type)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_storage_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
