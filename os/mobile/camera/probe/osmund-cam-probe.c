// SPDX-License-Identifier: GPL-2.0-only
/*
 * OSmund bring-up: is the Pixel 6 Pro's camera block safe to touch?
 *
 * Reads only. A read of a camera register while its power domain is off can
 * hang the phone, so this first asks the PMU, through the kernel's own PMU
 * register map, and touches the camera block only if both of its domains
 * are on and a block was asked for:
 *
 *   insmod osmund-cam-probe.ko             the three PMU words only
 *   insmod osmund-cam-probe.ko block=link1 then one camera register
 *
 * It never stays loaded: a successful run ends with "No such device".
 */

#include <linux/io.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/regmap.h>
#include <linux/soc/samsung/exynos-pmu.h>

#define PMU_CSIS_STATUS		0x2404
#define PMU_PDP_STATUS		0x2484
#define PMU_DCPHY_ISOLATION	0x3ebc

static char *block = "";
module_param(block, charp, 0444);
MODULE_PARM_DESC(block, "one camera register to read: link0-link7, sysreg or wdma");

static const struct {
	const char *name;
	phys_addr_t at;
	const char *what;
} blocks[] = {
	{ "link0", 0x1a440000, "CSIS link 0 version" },
	{ "link1", 0x1a450000, "CSIS link 1 version" },
	{ "link2", 0x1a460000, "CSIS link 2 version" },
	{ "link3", 0x1a470000, "CSIS link 3 version" },
	{ "link4", 0x1a480000, "CSIS link 4 version" },
	{ "link5", 0x1a490000, "CSIS link 5 version" },
	{ "link6", 0x1a4a0000, "CSIS link 6 version" },
	{ "link7", 0x1a4b0000, "CSIS link 7 version" },
	{ "sysreg", 0x1a420500, "PHY reset bits" },
	{ "wdma", 0x1a4d7404, "WDMA context 0 interrupt mask" },
};

static int __init osmund_cam_probe_init(void)
{
	unsigned int csis, pdp, iso, i;
	struct regmap *pmu;
	void __iomem *reg;
	int ret;

	if (!of_machine_is_compatible("google,gs101"))
		return -ENODEV;

	pmu = exynos_get_pmu_regmap();
	if (IS_ERR(pmu))
		return PTR_ERR(pmu);

	ret = regmap_read(pmu, PMU_CSIS_STATUS, &csis);
	ret = ret ?: regmap_read(pmu, PMU_PDP_STATUS, &pdp);
	ret = ret ?: regmap_read(pmu, PMU_DCPHY_ISOLATION, &iso);
	if (ret) {
		pr_err("osmund-cam-probe: PMU read failed: %d\n", ret);
		return ret;
	}
	pr_info("osmund-cam-probe: CSIS domain %s (%#x), PDP domain %s (%#x), PHY %s (%#x)\n",
		csis & 1 ? "on" : "OFF", csis, pdp & 1 ? "on" : "OFF", pdp,
		iso & 1 ? "released" : "isolated", iso);

	if (!*block)
		return -ENODEV;
	if (!(csis & 1) || !(pdp & 1)) {
		pr_err("osmund-cam-probe: a domain is off, not touching the camera block\n");
		return -EPERM;
	}

	for (i = 0; i < ARRAY_SIZE(blocks); i++) {
		if (strcmp(block, blocks[i].name))
			continue;
		reg = ioremap(blocks[i].at, 4);
		if (!reg)
			return -ENOMEM;
		pr_info("osmund-cam-probe: reading %pa (%s)\n", &blocks[i].at, blocks[i].what);
		pr_info("osmund-cam-probe: %s = %#010x\n", blocks[i].what, readl(reg));
		iounmap(reg);
		return -ENODEV;
	}
	pr_err("osmund-cam-probe: no block called %s\n", block);

	return -EINVAL;
}
module_init(osmund_cam_probe_init);

MODULE_DESCRIPTION("OSmund: read-only check of the Pixel 6 Pro's camera block");
MODULE_LICENSE("GPL");
