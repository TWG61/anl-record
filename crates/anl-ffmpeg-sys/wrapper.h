#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/hwcontext.h>
#ifndef ANL_LINUX
#include <libavutil/hwcontext_d3d11va.h>
#endif
#include <libavutil/rational.h>
#include <libavutil/mathematics.h>
#include <libavutil/error.h>
#include <libavutil/log.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavformat/avio.h>
#ifdef ANL_LINUX
#include <libswscale/swscale.h>
#endif
