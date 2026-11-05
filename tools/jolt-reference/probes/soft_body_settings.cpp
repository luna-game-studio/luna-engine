// Soft body shared settings: built constraint lists (edges, dihedral bends, LRAs), grouping, and three scenes.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/SoftBody/SoftBodySharedSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodyCreationSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodyMotionProperties.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <cstdio>
#include <functional>
using namespace JPH;
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer, ObjectLayer) const override { return true; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 1; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; } };
using Vertex = SoftBodySharedSettings::Vertex;

static Ref<SoftBodySharedSettings> Cloth(uint nx, uint nz, float sp, std::function<float(uint,uint)> im, SoftBodySharedSettings::VertexAttributes a, SoftBodySharedSettings::EBendType bt)
{
  Ref<SoftBodySharedSettings> s = new SoftBodySharedSettings;
  Vec3 off(-0.5f*sp*(nx-1), 0, -0.5f*sp*(nz-1));
  for (uint z=0;z<nz;++z) for (uint x=0;x<nx;++x) { Vertex v; (off + sp*Vec3(float(x),0,float(z))).StoreFloat3(&v.mPosition); v.mInvMass = im(x,z); s->mVertices.push_back(v); }
  auto vi=[nx](uint x,uint z){return x+z*nx;};
  for (uint z=0;z<nz-1;++z) for (uint x=0;x<nx-1;++x) { s->AddFace(SoftBodySharedSettings::Face(vi(x,z),vi(x,z+1),vi(x+1,z))); s->AddFace(SoftBodySharedSettings::Face(vi(x+1,z),vi(x,z+1),vi(x+1,z+1))); }
  s->CreateConstraints(&a,1,bt);
  return s;
}
static Ref<SoftBodySharedSettings> MakeSphere(float r, uint nt, uint np, SoftBodySharedSettings::VertexAttributes a)
{
  Ref<SoftBodySharedSettings> s = new SoftBodySharedSettings; Vertex v;
  (r*Vec3::sUnitSpherical(0,0)).StoreFloat3(&v.mPosition); s->mVertices.push_back(v);
  (r*Vec3::sUnitSpherical(JPH_PI,0)).StoreFloat3(&v.mPosition); s->mVertices.push_back(v);
  for (uint t=1;t<nt-1;++t) for (uint p=0;p<np;++p) { (r*Vec3::sUnitSpherical(JPH_PI*t/(nt-1), 2.0f*JPH_PI*p/np)).StoreFloat3(&v.mPosition); s->mVertices.push_back(v); }
  auto vi=[nt,np](uint t,uint p)->uint{ if(t==0) return 0; if(t==nt-1) return 1; return 2+(t-1)*np+p%np; };
  SoftBodySharedSettings::Face f;
  for (uint p=0;p<np;++p){ for(uint t=0;t<nt-2;++t){ f.mVertex[0]=vi(t,p); f.mVertex[1]=vi(t+1,p); f.mVertex[2]=vi(t+1,p+1); s->AddFace(f); if(t>0){ f.mVertex[1]=vi(t+1,p+1); f.mVertex[2]=vi(t,p+1); s->AddFace(f);} }
    f.mVertex[0]=vi(nt-2,p+1); f.mVertex[1]=vi(nt-2,p); f.mVertex[2]=vi(nt-1,0); s->AddFace(f); }
  s->CreateConstraints(&a,1,SoftBodySharedSettings::EBendType::None);
  return s;
}
static unsigned long long Fnv(unsigned long long h, uint v) { return (h ^ v) * 1099511628211ull; }
static void Dump(const char *name, const SoftBodySharedSettings &s)
{
  printf("%s: v=%zu f=%zu e=%zu d=%zu lra=%zu\n", name, s.mVertices.size(), s.mFaces.size(), s.mEdgeConstraints.size(), s.mDihedralBendConstraints.size(), s.mLRAConstraints.size());
  printf("%s edges:", name); for (auto &e : s.mEdgeConstraints) printf(" %u-%u", e.mVertex[0], e.mVertex[1]); printf("\n");
  printf("%s dihedral:", name); for (auto &d : s.mDihedralBendConstraints) printf(" %u,%u,%u,%u:%.6f", d.mVertex[0], d.mVertex[1], d.mVertex[2], d.mVertex[3], d.mInitialAngle); printf("\n");
  printf("%s lra:", name); for (auto &l : s.mLRAConstraints) printf(" %u-%u", l.mVertex[0], l.mVertex[1]); printf("\n");
}
int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  using A = SoftBodySharedSettings::VertexAttributes;
  {
    Ref<SoftBodySharedSettings> s = Cloth(6, 6, 0.2f, [](uint, uint z){ return z == 0? 0.0f : 1.0f; }, A(1.0e-4f, 1.0e-4f, 1.0e-3f, SoftBodySharedSettings::ELRAType::GeodesicDistance, 1.1f), SoftBodySharedSettings::EBendType::Dihedral);
    s->Optimize(); Dump("small", *s);
    Ref<SoftBodySharedSettings> big = Cloth(40, 40, 0.05f, [](uint x, uint z){ return (x == 0 || x == 39) && z == 0? 0.0f : 1.0f; }, A(1.0e-5f, 1.0e-5f, 1.0e-5f), SoftBodySharedSettings::EBendType::Distance);
    SoftBodySharedSettings::OptimizationResults r; big->Optimize(r);
    unsigned long long h = 1469598103934665603ull; for (auto &e : big->mEdgeConstraints) { h = Fnv(h, e.mVertex[0]); h = Fnv(h, e.mVertex[1]); }
    printf("bigedges:"); for (auto &e : big->mEdgeConstraints) printf(" %u-%u", e.mVertex[0], e.mVertex[1]); printf("\n"); printf("big: e=%zu edgehash %llu remap %u %u %u %u %u\n", big->mEdgeConstraints.size(), h, r.mEdgeRemap[0], r.mEdgeRemap[1], r.mEdgeRemap[2], r.mEdgeRemap[3], r.mEdgeRemap[4]);
    Ref<SoftBodySharedSettings> cube = SoftBodySharedSettings::sCreateCube(6, 0.2f);
    h = 1469598103934665603ull; for (auto &e : cube->mEdgeConstraints) { h = Fnv(h, e.mVertex[0]); h = Fnv(h, e.mVertex[1]); }
    unsigned long long hv = 1469598103934665603ull; for (auto &v : cube->mVolumeConstraints) for (int i = 0; i < 4; ++i) hv = Fnv(hv, v.mVertex[i]);
    printf("cube: e=%zu edgehash %llu volhash %llu\n", cube->mEdgeConstraints.size(), h, hv);
  }
  for (int scene = 0; scene < 3; ++scene) {
    PhysicsSystem ps; ps.Init(1024, 0, 1024, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    Ref<SoftBodySharedSettings> s;
    SoftBodyCreationSettings sb;
    if (scene == 0) {
      const uint n = 20;
      s = Cloth(n, n, 0.1f, [n](uint x, uint z){ return (x == 0 || x == n - 1) && (z == 0 || z == n - 1)? 0.0f : 1.0f; }, A(1.0e-5f, 1.0e-5f, 1.0e-5f), SoftBodySharedSettings::EBendType::None);
      s->Optimize();
      sb = SoftBodyCreationSettings(s, RVec3(0, 2, 0), Quat::sIdentity(), 1);
    } else if (scene == 1) {
      ps.SetGravity(Vec3::sZero());
      s = MakeSphere(1.0f, 10, 20, A(1.0e-4f, 1.0e-4f, 1.0e-3f)); s->Optimize();
      sb = SoftBodyCreationSettings(s, RVec3(0, 0, 0), Quat::sIdentity(), 1);
      sb.mPressure = 2000.0f;
    } else {
      s = new SoftBodySharedSettings;
      for (Vec3 p : { Vec3(0, 0, 0), Vec3(0, -1, 0), Vec3(0, -2, 0), Vec3(1, -2, 0), Vec3(2, -2, 0) }) { Vertex v; p.StoreFloat3(&v.mPosition); v.mInvMass = s->mVertices.empty()? 0.0f : 1.0f; s->mVertices.push_back(v); }
      s->mRodStretchShearConstraints = { { 0, 1 }, { 1, 2 }, { 2, 3 }, { 4, 3 } };
      s->mRodBendTwistConstraints = { { 0, 1 }, { 1, 2 }, { 2, 3 } };
      s->CalculateRodProperties(); s->Optimize();
      sb = SoftBodyCreationSettings(s, RVec3::sZero(), Quat::sIdentity(), 1);
      sb.mNumIterations = 20;
    }
    sb.mAllowSleeping = false;
    Body *b = bi.CreateSoftBody(sb); bi.AddBody(b->GetID(), EActivation::Activate);
    auto *mp = static_cast<SoftBodyMotionProperties *>(b->GetMotionProperties());
    for (int step = 1; step <= 120; ++step) {
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
      if (step == 1 || step == 10 || step == 60 || step == 120) {
        RMat44 com = b->GetCenterOfMassTransform();
        RVec3 p = b->GetPosition(); Vec3 v = b->GetLinearVelocity();
        uint vi = scene == 0? 10 + 10 * 20 : scene == 1? 5 : 4;
        RVec3 w = com * mp->GetVertex(vi).mPosition;
        printf("scene %d step %d pos (%.7f %.7f %.7f) vel (%.7f %.7f %.7f) vol %.7f v%u (%.7f %.7f %.7f)\n", scene, step, p.GetX(), p.GetY(), p.GetZ(), v.GetX(), v.GetY(), v.GetZ(), mp->GetVolume(), vi, w.GetX(), w.GetY(), w.GetZ());
      }
    }
  }
  return 0;
}
