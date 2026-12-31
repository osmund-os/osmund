/* Prints the numbers src/sys.rs is held to, from the kernel's own headers: cc uapi.c && ./a.out */
#include <linux/media.h>
#include <linux/v4l2-subdev.h>
#include <linux/videodev2.h>
#include <stddef.h>
#include <stdio.h>
#define N(x) printf("%-52s %#lx\n", #x, (unsigned long)(x))
#define O(s, f) printf("%-52s %zu\n", #s "." #f, offsetof(struct s, f))
#define S(s) printf("%-52s %zu\n", "sizeof " #s, sizeof(struct s))
int main(void)
{
	N(VIDIOC_QUERYCAP); N(VIDIOC_S_FMT); N(VIDIOC_REQBUFS); N(VIDIOC_QUERYBUF); N(VIDIOC_QBUF); N(VIDIOC_DQBUF);
	N(VIDIOC_STREAMON); N(VIDIOC_STREAMOFF); N(VIDIOC_S_CTRL); N(VIDIOC_QUERYCTRL); N(VIDIOC_G_EXT_CTRLS);
	N(VIDIOC_SUBDEV_S_FMT); N(MEDIA_IOC_DEVICE_INFO); N(MEDIA_IOC_SETUP_LINK); N(MEDIA_IOC_G_TOPOLOGY);
	O(v4l2_format, fmt.pix.width); O(v4l2_format, fmt.pix.bytesperline); O(v4l2_format, fmt.pix.sizeimage);
	O(v4l2_buffer, sequence); O(v4l2_buffer, memory); O(v4l2_buffer, m); O(v4l2_buffer, length);
	O(v4l2_ext_control, value64); S(v4l2_ext_control); O(v4l2_ext_controls, controls); O(v4l2_queryctrl, minimum);
	O(v4l2_subdev_format, format.code); O(v4l2_subdev_format, stream);
	O(media_v2_interface, devnode); S(media_v2_interface); S(media_v2_entity); S(media_v2_pad); S(media_v2_link);
	O(media_link_desc, sink); O(media_link_desc, flags); O(media_v2_topology, ptr_entities); O(media_v2_topology, ptr_links);
	N(MEDIA_LNK_FL_ENABLED); N(MEDIA_LNK_FL_IMMUTABLE); N(MEDIA_LNK_FL_INTERFACE_LINK); N(MEDIA_PAD_FL_SINK); N(MEDIA_PAD_FL_SOURCE);
	N(MEDIA_INTF_T_V4L_VIDEO); N(MEDIA_INTF_T_V4L_SUBDEV); N(V4L2_CAP_VIDEO_CAPTURE); N(V4L2_CAP_STREAMING);
	N(V4L2_BUF_FLAG_ERROR); N(V4L2_CTRL_FLAG_READ_ONLY); N(V4L2_CTRL_FLAG_DISABLED); N(V4L2_COLORSPACE_RAW); N(MEDIA_LNK_FL_LINK_TYPE);
	return 0;
}
