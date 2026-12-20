/* Minimal stand-in for <d3d11.h> so bindgen/clang can parse FFmpeg's
 * hwcontext_d3d11va.h without the Windows SDK. Only opaque pointers are needed. */
#ifndef ANL_STUB_D3D11_H
#define ANL_STUB_D3D11_H
typedef unsigned int UINT;
typedef struct ID3D11Device ID3D11Device;
typedef struct ID3D11DeviceContext ID3D11DeviceContext;
typedef struct ID3D11VideoDevice ID3D11VideoDevice;
typedef struct ID3D11VideoContext ID3D11VideoContext;
typedef struct ID3D11Texture2D ID3D11Texture2D;
#endif
