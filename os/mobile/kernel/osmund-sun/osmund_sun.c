// SPDX-License-Identifier: GPL-2.0-only
/*
 * Outdoor brightness for the Pixel 6 Pro's panel (Samsung S6E3HC3), by OSmund.
 *
 * The panel driver offers the normal range, 4 to 2047. The panel also has a high brightness range,
 * 2232 to 3152, meant for sunlight and for short times: it draws more current and heats the panel.
 * This module switches to it for a limited time and always goes back by itself.
 *
 *   echo "LEVEL SECONDS" > /sys/kernel/osmund_sun/level     2232 to 3152, 1 to 600 s; 0 goes back now
 */
#include <linux/backlight.h>
#include <linux/device/bus.h>
#include <linux/kobject.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/workqueue.h>

#include <drm/drm_mipi_dsi.h>
#include <video/mipi_display.h>

#define PANEL		"1c2c0000.dsi.0"
#define SUN_LOW		2232
#define SUN_HIGH	3152
#define SUN_LONGEST	600
/* The panel's own control byte: brightness on, and the two high brightness bits */
#define CONTROL_NORMAL	0x20
#define CONTROL_SUN	0xe0

static struct mipi_dsi_device *panel;
static struct backlight_device *light;
static struct kobject *folder;
static DEFINE_MUTEX(lock);
static unsigned int now;

static int control(u8 value)
{
	return mipi_dsi_dcs_write(panel, MIPI_DCS_WRITE_CONTROL_DISPLAY, &value, 1);
}

static int normal(void)
{
	int level, bits;

	lockdep_assert_held(&lock);
	if (!now)
		return 0;
	/* The panel driver sends its level again, then the high bits go */
	level = backlight_update_status(light);
	bits = control(CONTROL_NORMAL);
	if (level < 0 || bits < 0)
		return level < 0 ? level : bits;
	now = 0;
	return 0;
}

static void back(struct work_struct *work);
static DECLARE_DELAYED_WORK(later, back);

static void back(struct work_struct *work)
{
	guard(mutex)(&lock);
	if (normal())
		schedule_delayed_work(&later, HZ);
}

static ssize_t level_show(struct kobject *k, struct kobj_attribute *a, char *buf)
{
	return sysfs_emit(buf, "%u\n", now);
}

static ssize_t level_store(struct kobject *k, struct kobj_attribute *a, const char *buf, size_t n)
{
	unsigned int level, seconds = 0;
	int ret;

	if (sscanf(buf, "%u %u", &level, &seconds) < 1)
		return -EINVAL;
	if (level && (level < SUN_LOW || level > SUN_HIGH || !seconds || seconds > SUN_LONGEST))
		return -EINVAL;

	cancel_delayed_work_sync(&later);
	guard(mutex)(&lock);
	if (!level) {
		ret = normal();
	} else if (backlight_is_blank(light)) {
		ret = -EBUSY;
	} else {
		/* Set first: whatever fails after this, the way back is taken */
		now = level;
		ret = control(CONTROL_SUN);
		if (ret >= 0)
			ret = mipi_dsi_dcs_set_display_brightness_large(panel, level);
		if (ret < 0)
			seconds = 0;
	}
	if (now)
		schedule_delayed_work(&later, seconds * HZ);
	return ret < 0 ? ret : n;
}

static struct kobj_attribute level_file = __ATTR(level, 0600, level_show, level_store);

static int __init sun_init(void)
{
	struct device *dev = bus_find_device_by_name(&mipi_dsi_bus_type, NULL, PANEL);
	int ret = -ENODEV;

	if (!dev)
		return -ENODEV;
	panel = to_mipi_dsi_device(dev);
	light = backlight_device_get_by_name(PANEL);
	if (!light || !of_device_is_compatible(dev->of_node, "samsung,s6e3hc3"))
		goto fail;
	ret = -ENOMEM;
	folder = kobject_create_and_add("osmund_sun", kernel_kobj);
	if (!folder)
		goto fail;
	ret = sysfs_create_file(folder, &level_file.attr);
	if (!ret)
		return 0;
	kobject_put(folder);
fail:
	if (light)
		put_device(&light->dev);
	put_device(dev);
	return ret;
}

static void __exit sun_exit(void)
{
	kobject_put(folder);
	cancel_delayed_work_sync(&later);
	scoped_guard(mutex, &lock)
		normal();
	put_device(&light->dev);
	put_device(&panel->dev);
}

module_init(sun_init);
module_exit(sun_exit);
MODULE_DESCRIPTION("Outdoor brightness for the S6E3HC3 panel, for a limited time");
MODULE_LICENSE("GPL");
